"""Create a versioned GitHub Release from an already published PlazCode feed.
No secrets or local install data are packaged. Existing published releases are
never edited; an interrupted draft can be completed by rerunning the workflow.
"""
import base64, hashlib, io, json, os, pathlib, re, subprocess, time, urllib.request, zipfile

def gh(*args):
    attempts=6 if (args[:2] in [('release','upload'),('release','edit'),('release','view')] or args[:1]==('api',)) else 1
    for attempt in range(attempts):
        try:return subprocess.check_output(['gh',*args],text=True)
        except subprocess.CalledProcessError:
            if attempt+1==attempts:raise
            time.sleep(min(2**attempt,8))
def fetch(url):
    with urllib.request.urlopen(url,timeout=60) as r:
        data=r.read(64*1024*1024+1)
    if len(data)>64*1024*1024: raise ValueError('Release download exceeds 64 MB')
    return data

def checked_release_body(body,long_notes=False):
    characters=len(body.encode('utf-16-le'))//2
    # Owner exception (2026-11-28, 1.25.0 only): an entry may set github.long_release_notes to publish notes
    # longer than 1,999 characters. GitHub's own limit is 125,000, so stay well under it. Default stays 1,999.
    if long_notes:
        if characters>=100000:raise ValueError(f'GitHub release description is {characters} characters; the hard limit is 100,000.')
        return body
    if characters>=2000:
        raise ValueError(f'GitHub release description is {characters} characters; shorten it to at most 1999. Use the entry github fields for a concise release-only summary; keep full details in the changelog.')
    return body

def notes(feed):
    version=feed['version'];entry=next(x for x in feed['release_notes'] if x['version']==version)
    entry={**entry,**entry.get('github',{})}
    # Owner's format (2026-10-25, docs/vault/release-format.md): Discord bold marks, ***...*** for the
    # section titles, every item on its own "- " line, no role mention, under 2,000 characters.
    lines=['✨ **PlazCode '+version+'**',entry['summary'],'']
    sections=entry.get('sections')
    if sections is None:
        sections=[{'title':title,'items':entry.get(key,[])} for key,title in [('added',"✨ What's new"),('improved','💡 Improvements'),('fixed',"🛠️ What's fixed"),('notes','🧪 What was checked')]]
    for section in sections:
        if section.get('items'):lines+=['***'+section['title']+'***']+['- '+x for x in section['items']]+['']
    lines+=['***📥 How to update***','- Open PlazCode, or choose Updates → Update now.',
            '- Manual downloads: PlazCode-'+version+'.zip for Windows, PlazCode-macOS-'+version+'.zip for Mac, PlazCode-Linux-'+version+'.tar.gz for Linux, or PlazCode-Firefox-'+version+'.zip for Firefox.',
            '- Reload your extension and refresh your AI tabs. Firefox users: reload the temporary add-on after restarting Firefox.',
            '- Your settings, memory and connections are kept.']
    return 'PlazCode '+version+': '+entry['title'],checked_release_body('\n'.join(lines)+'\n',bool(entry.get('long_release_notes')))

def validate_archive(data,version,platform="windows"):
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        if archive.testzip() is not None:raise ValueError('ZIP checksum failure')
        names=archive.namelist()
        if len(names)!=len(set(names)):raise ValueError('ZIP contains duplicate entries')
        for path in ['PlazCode/manifest.json','PlazCode/PlazCode-Extension/manifest.json']:
            manifest=json.loads(archive.read(path))
            if manifest['version']!=version:raise ValueError('ZIP version does not match feed: '+path)
            if manifest.get('version_name',manifest['version'])!=manifest['version']:raise ValueError('Extension display version contradicts release version: '+path)
        if platform=='windows' and 'PlazCode/PlazCode.exe' not in archive.namelist():raise ValueError('Windows desktop executable missing')
        if platform=='macos' and 'PlazCode/PlazCode.exe' in archive.namelist():raise ValueError('Mac download must not contain the Windows executable')
        # Windows archives no longer bundle macOS; older combined downloads remain valid.
        if platform=='macos' or any(name.startswith('PlazCode/PlazCode.app/') for name in names):
            import plistlib, struct
            app='PlazCode/PlazCode.app/Contents/'
            if tuple(map(int,plistlib.loads(archive.read(app+'Info.plist'))['CFBundleShortVersionString'].split('.')))>tuple(map(int,version.split('.'))):raise ValueError('Mac app version exceeds package version')
            binary=archive.read(app+'MacOS/PlazCode')
            if binary[:4]!=bytes.fromhex('cafebabe'):raise ValueError('Universal Mac application missing')
            count=struct.unpack('>I',binary[4:8])[0]
            architectures={struct.unpack('>I',binary[8+i*20:12+i*20])[0] for i in range(count)}
            if not {0x01000007,0x0100000c}.issubset(architectures):raise ValueError('Mac architecture missing')


def validate_linux_archive(data,version):
    """1.24.33: the Linux download (.tar.gz): only files and folders under PlazCode/, the Linux program runnable,
    the release version in both manifests, no Windows or Mac programs."""
    import tarfile
    with tarfile.open(fileobj=io.BytesIO(data),mode='r:gz') as archive:
        members=archive.getmembers();names=[m.name for m in members]
        if len(names)!=len(set(names)):raise ValueError('Linux archive contains duplicate entries')
        for m in members:
            if not (m.isfile() or m.isdir()):raise ValueError('Linux archive may contain only files and folders')
            if m.name.startswith('/') or '..' in m.name.split('/') or not (m.name=='PlazCode' or m.name.startswith('PlazCode/')):raise ValueError('Unsafe Linux archive path')
        program=archive.getmember('PlazCode/PlazCode')
        if archive.extractfile(program).read(4)!=b'\x7fELF' or not program.mode&0o111:raise ValueError('Linux program missing or not runnable')
        for path in ['PlazCode/manifest.json','PlazCode/PlazCode-Extension/manifest.json']:
            if json.loads(archive.extractfile(path).read())['version']!=version:raise ValueError('Linux archive version does not match feed: '+path)
        if any(n.endswith(('.exe','.command')) or n.startswith('PlazCode/PlazCode.app/') for n in names):raise ValueError('Linux download must not carry Windows or Mac programs')

def main():
    repo=os.environ['GITHUB_REPOSITORY'];commit=os.environ['GITHUB_SHA']
    if not re.fullmatch(r'[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+',repo) or not re.fullmatch(r'[a-f0-9]{40}',commit):raise ValueError('Invalid repository or commit')
    root='https://raw.githubusercontent.com/'+repo+'/'+commit+'/'
    from release_feed import validate
    raw=fetch(root+'latest.json');feed=validate(json.loads(raw),raw);version=feed['version']
    mac_raw=fetch(root+'latest-macos.json');mac_feed=validate(json.loads(mac_raw),mac_raw)
    if mac_feed['version']!=version or mac_feed['sha256']!=feed['platforms']['macos']['sha256']:raise ValueError('Platform feed mismatch')
    if not re.fullmatch(r'\d+\.\d+\.\d+',version):raise ValueError('Invalid release version')
    # 1.24.33: Linux has its own feed; older releases have none.
    try:linux_raw=fetch(root+'latest-linux.json')
    except Exception:linux_raw=None
    linux_feed=validate(json.loads(linux_raw),linux_raw) if linux_raw else None
    if linux_feed and linux_feed['version']!=version:raise ValueError('Linux feed version mismatch')
    tag='v'+version
    try:existing=json.loads(gh('release','view',tag,'--repo',repo,'--json','isDraft'))
    except subprocess.CalledProcessError:existing=None
    if existing and not existing['isDraft']:
        print('Version is already published; leaving it unchanged.');return
    title,body=notes(feed)
    assets=[]
    downloads=[('PlazCode-'+version+'.zip','windows',feed['sha256']),('PlazCode-macOS-'+version+'.zip','macos',feed['platforms']['macos']['sha256'])]
    if linux_feed:downloads.append(('PlazCode-Linux-'+version+'.tar.gz','linux',linux_feed['sha256']))
    for name,platform,expected_hash in downloads:
        data=fetch(root+name)
        content=json.loads(gh('api','repos/'+repo+'/contents/'+name+'?ref='+commit))
        actual=hashlib.sha1(b'blob '+str(len(data)).encode()+b'\0'+data).hexdigest()
        if actual!=content['sha']:raise ValueError('Repository ZIP hash mismatch')
        if hashlib.sha256(data).hexdigest()!=expected_hash:raise ValueError('Update SHA-256 mismatch')
        (validate_linux_archive(data,version) if platform=='linux' else validate_archive(data,version,platform));pathlib.Path(name).write_bytes(data);assets.append(name)
    pathlib.Path('release-notes.md').write_text(body)
    # Extra assets. Defaults keep the established behavior; the private-source pipeline sets
    # PLAZCODE_PUBLISH_SOURCE=0 (no source zip) and PLAZCODE_PROVENANCE=0 (no GitHub attestation,
    # which is unavailable for private repositories on most plans).
    extra=['PlazCode-Firefox-'+version+'.zip']+(['install-linux.sh'] if linux_feed else [])
    if os.environ.get('PLAZCODE_PUBLISH_SOURCE','1')!='0':extra.insert(0,'PlazCode-source-'+version+'.zip')
    if os.environ.get('PLAZCODE_PROVENANCE','1')!='0':extra.append('PlazCode-'+version+'.sigstore.json')
    for name in extra:
        data=fetch(root+name);content=json.loads(gh('api','repos/'+repo+'/contents/'+name+'?ref='+commit))
        if hashlib.sha1(b'blob '+str(len(data)).encode()+b'\0'+data).hexdigest()!=content['sha']:raise ValueError('Source/provenance repository hash mismatch')
        pathlib.Path(name).write_bytes(data);assets.append(name)
    if os.environ.get('PLAZCODE_PROVENANCE','1')!='0':
        for name in assets[:4]:gh('attestation','verify',name,'--repo',repo)
    if not existing:gh('release','create',tag,'--repo',repo,'--target',commit,'--draft','--title',title,'--notes-file','release-notes.md')
    gh('release','upload',tag,*assets,'--repo',repo,'--clobber')
    current=json.loads(gh('api','repos/'+repo+'/contents/latest.json?ref=main'))
    current=json.loads(base64.b64decode(current['content']))
    gh('release','edit',tag,'--repo',repo,'--draft=false','--latest='+str(current['version']==version).lower())
    print('Published https://github.com/'+repo+'/releases/tag/'+tag)
if __name__=='__main__':main()



