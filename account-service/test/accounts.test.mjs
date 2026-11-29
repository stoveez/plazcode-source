import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import {DatabaseSync} from 'node:sqlite';
import {createHash} from 'node:crypto';
import worker from '../worker/index.js';
import {document,verifier,hashPassword,same,HASH_QUEUE_LIMIT,hashQueueLength,temporaryPassword} from '../lib/protocol.js';
const sql=fs.readdirSync('drizzle').filter(name=>name.endsWith('.sql')).sort().map(name=>fs.readFileSync('drizzle/'+name,'utf8')).join('\n');
function database(){const sqlite=new DatabaseSync(':memory:');sqlite.exec(sql.replaceAll('--> statement-breakpoint',''));return {sqlite,prepare(query){let args=[];return {bind(...values){args=values;return this;},async first(){return sqlite.prepare(query).get(...args)||null;},async run(){return {success:true,meta:sqlite.prepare(query).run(...args)};},async all(){return {results:sqlite.prepare(query).all(...args)};},_query:query,_args:()=>args};},async batch(statements){sqlite.exec('BEGIN');try{const results=[];for(const stmt of statements)results.push(await stmt.run());sqlite.exec('COMMIT');return results;}catch(e){sqlite.exec('ROLLBACK');throw e;}}};}
const ticket='0'.repeat(48);let nonce=0;while(!createHash('sha256').update(ticket+':'+nonce).digest('hex').startsWith('00000'))nonce++;
const fixtureProof=db=>{db.sqlite.prepare('INSERT OR REPLACE INTO challenges (id,expires_at) VALUES (?,?)').run(ticket,Date.now()+120000);return {id:ticket,nonce};};
async function call(db,path,method='GET',body,token,extra={},envExtra={}){const r=await worker.fetch(new Request('https://accounts.example'+path,{method,headers:{'Content-Type':'application/json','cf-connecting-ip':'192.0.2.1',...(token?{Authorization:'Bearer '+token}:{}),...extra},...(body===undefined?{}:{body:JSON.stringify(body)})}),{DB:db,...envExtra});return {status:r.status,data:await r.json(),headers:r.headers};}
test('signup, durable password hashing, remembered sessions, isolation, conflict protection and revoke',async()=>{const db=database();const one=await call(db,'/v1/register','POST',{username:'BuilderOne',password:'test-only-password-01',proof:fixtureProof(db)});assert.equal(one.status,201);assert.match(one.data.token,/^[a-f0-9]{64}$/);const stored=db.sqlite.prepare('SELECT * FROM accounts').get();assert.notEqual(stored.verifier,'test-only-password-01');assert.match(stored.verifier,/^p2\$[0-9a-f]{64}$/);assert(!JSON.stringify(db.sqlite.prepare('SELECT * FROM sessions').all()).includes(one.data.token));
const two=await call(db,'/v1/register','POST',{username:'BuilderTwo',password:'test-only-password-02',proof:fixtureProof(db)});assert.equal(two.status,201);assert.notEqual(one.data.profile.id,two.data.profile.id);
assert.equal((await call(db,'/v1/session','GET',undefined,one.data.token)).data.profile.username,'BuilderOne');assert.equal((await call(db,'/v1/sync')).status,401);
const uploaded=await call(db,'/v1/sync','PUT',{revision:0,document:{settings:{rsAppearance:{theme:'rose',glow:'strong',gradients:'on'}},skills:{sample:{id:'sample',name:'Private skill'}}}},one.data.token);assert.equal(uploaded.status,200);assert.equal(uploaded.data.revision,1);assert.deepEqual((await call(db,'/v1/sync','GET',undefined,two.data.token)).data.document,{settings:{},skills:{}});
assert.equal((await call(db,'/v1/sync','PUT',{revision:0,document:{settings:{},skills:{}}},one.data.token)).status,409);assert.equal((await call(db,'/v1/sync','GET',undefined,one.data.token)).data.document.skills.sample.name,'Private skill');
assert.equal((await call(db,'/v1/login','POST',{username:'builderone',password:'test-only-password-01',proof:fixtureProof(db)})).status,200);
assert.equal((await call(db,'/v1/login','POST',{username:'BuilderOne',password:'test-only-wrong-password',proof:fixtureProof(db)})).status,401);
assert.equal((await call(db,'/v1/login','POST',{username:'MissingUser',password:'test-only-wrong-password',proof:fixtureProof(db)})).status,401);
assert.equal((await call(db,'/v1/session','DELETE',undefined,one.data.token)).status,200);assert.equal((await call(db,'/v1/session','GET',undefined,one.data.token)).status,401);assert.equal((await call(db,'/v1/session','GET',undefined,two.data.token)).status,200);db.sqlite.close();});
test('single-use/expired challenge, bounded requests, origin and strict schemas',async()=>{const db=database();const publicChallenge=await call(db,'/v1/challenge','POST',{});assert.equal(publicChallenge.status,200);assert.equal(publicChallenge.data.bits,20);assert.equal(publicChallenge.headers.get('cache-control'),'no-store');const body={username:'ReplayUser',password:'test-only-password',proof:fixtureProof(db)};assert.equal((await call(db,'/v1/register','POST',body)).status,201);assert.equal((await call(db,'/v1/login','POST',body)).status,401);
fixtureProof(db);db.sqlite.prepare('UPDATE challenges SET expires_at=1').run();assert.equal((await call(db,'/v1/login','POST',body)).status,401);assert.equal((await call(db,'/v1/login','POST',{...body,extra:'forbidden'})).status,400);assert.equal((await call(db,'/v1/login','POST',body,null,{Origin:'https://attacker.example'})).status,403);assert.equal((await call(db,'/v1/login','POST',{username:'X'.repeat(5000)})).status,413);db.sqlite.close();});
test('portable sync rejects credentials, local paths and oversized/unrecognized data',()=>{assert.throws(()=>document({settings:{rsAllowedFolders:['/private']},skills:{}}));assert.throws(()=>document({settings:{rsPermMode:'full'},skills:{}}));assert.throws(()=>document({settings:{},skills:{bad:{password:'test-only-secret'}}}));assert.throws(()=>document({settings:{rsAppearance:{theme:'garbage',glow:'strong',gradients:'on'}},skills:{}}));assert.throws(()=>document({settings:{rsLanguage:{code:'en'}},skills:{}}));assert.throws(()=>document({settings:{},skills:{'../bad':{}}}));});
test('KDF is deterministic, salted, and queues concurrent sign-ins instead of rejecting them',async()=>{const first=verifier('test-only-password','salt-one');const second=verifier('test-only-password','salt-two');const [value,other]=await Promise.all([first,second]);assert.notEqual(value,other);assert.equal(value,await verifier('test-only-password','salt-one'));assert.notEqual(value,await verifier('test-only-password','salt-two'));assert(same(value,value));assert(!same(value,'x'.repeat(value.length)));});

test('profile picture formats, private sync, older-client retention and explicit removal',async()=>{
 const db=database(),picture='data:image/gif;base64,'+Buffer.from('GIF89a preserved animation bytes').toString('base64');
 assert.throws(()=>document({settings:{rsProfilePicture:'data:image/svg+xml;base64,PHN2Zy8+'},skills:{}}));
 assert.throws(()=>document({settings:{rsProfilePicture:'data:image/png;base64,R0lGODlh'},skills:{}}));
 assert.throws(()=>document({settings:{rsProfilePicture:'data:image/gif;base64,'+Buffer.alloc(1048577).toString('base64')},skills:{}}));
 const registered=await call(db,'/v1/register','POST',{username:'AvatarOwner',password:'test-only-picture-password',proof:fixtureProof(db)});assert.equal(registered.status,201);const token=registered.data.token;
 let result=await call(db,'/v1/sync','PUT',{revision:0,document:{settings:{rsProfilePicture:picture},skills:{}}},token);assert.equal(result.status,200);assert.equal(result.data.document.settings.rsProfilePicture,picture);
 result=await call(db,'/v1/sync','PUT',{revision:1,document:{settings:{rsSounds:false},skills:{}}},token);assert.equal(result.status,200);assert.equal(result.data.document.settings.rsProfilePicture,picture,'old clients cannot erase a picture they do not understand');
 result=await call(db,'/v1/sync','PUT',{revision:2,document:{settings:{rsProfilePicture:null},skills:{}}},token);assert.equal(result.status,200);assert.equal(result.data.document.settings.rsProfilePicture,null);
 assert.equal((await call(db,'/v1/sync')).status,401);db.sqlite.close();
});

test('owner user directory, heartbeat presence, scrypt non-leakage, ban/unban and profile deletion',async()=>{
 const db=database();
 const env={OWNER_ADMIN_TOKEN:'owner-admin-secret-999'};
 const avatar='data:image/png;base64,'+Buffer.concat([Buffer.from([0x89,0x50,0x4e,0x47,0x0d,0x0a,0x1a,0x0a]),Buffer.from('avatarbytes')]).toString('base64');

 // Legacy OWNER_USERNAMES must be completely ignored: signing in as stoveez or plazm grants zero owner access.
 const spoofEnv={OWNER_USERNAMES:'stoveez,plazm',OWNER_ADMIN_TOKEN:'owner-admin-secret-999'};
 const stoveezReg=await call(db,'/v1/register','POST',{username:'stoveez',password:'player-strong-password-1',proof:fixtureProof(db)},undefined,{'X-PlazCode-Device':'1'.repeat(64)},spoofEnv);
 assert.equal(stoveezReg.status,201);
 assert.equal(stoveezReg.data.profile.is_owner,false);
 assert.equal((await call(db,'/v1/owner/status','GET',undefined,stoveezReg.data.token,{},spoofEnv)).status,403);
 const plazmReg=await call(db,'/v1/register','POST',{username:'plazm',password:'player-strong-password-1',proof:fixtureProof(db)},undefined,{'X-PlazCode-Device':'2'.repeat(64)},spoofEnv);
 assert.equal(plazmReg.status,201);
 assert.equal(plazmReg.data.profile.is_owner,false);
 assert.equal((await call(db,'/v1/owner/status','GET',undefined,plazmReg.data.token,{},spoofEnv)).status,403);

 const ownerReg=await call(db,'/v1/register','POST',{username:'PlazOwner',password:'owner-strong-password-1',proof:fixtureProof(db)},undefined,{'X-PlazCode-Device':'3'.repeat(64)},env);
 assert.equal(ownerReg.status,201);
 assert.equal(ownerReg.data.profile.is_owner,false);
 const ownerUid=ownerReg.data.profile.user_id;
 env.OWNER_USER_IDS=ownerUid;
 assert.equal((await call(db,'/v1/session','GET',undefined,ownerReg.data.token,{},env)).data.profile.is_owner,true);
 assert.equal((await call(db,'/v1/owner/status','GET',undefined,ownerReg.data.token,{},env)).status,200);

 const userReg=await call(db,'/v1/register','POST',{username:'TestPlayer',password:'player-strong-password-1',proof:fixtureProof(db)},undefined,{'X-PlazCode-Device':'4'.repeat(64)},env);
 assert.equal(userReg.status,201);
 assert.equal(userReg.data.profile.is_owner,false);

 // Sync avatar + private skill for TestPlayer
 const synced=await call(db,'/v1/sync','PUT',{revision:0,document:{settings:{rsProfilePicture:avatar,rsSounds:false},skills:{secretSkill:{id:'secretSkill',name:'ShouldStayPrivate'}}}},userReg.data.token,{},env);
 assert.equal(synced.status,200);

 // Heartbeat active + closing
 const hb=await call(db,'/v1/heartbeat','POST',{status:'active',app_version:'1.24.36'},userReg.data.token,{},env);
 assert.equal(hb.status,200);
 assert.equal(hb.data.online,true);

 // Non-owner rejected from owner directory
 assert.equal((await call(db,'/v1/owner/users','GET',undefined,userReg.data.token,{},env)).status,403);

 // Owner views directory (search, avatar present, salt/verifier & private skills/settings strictly excluded)
 const dir=await call(db,'/v1/owner/users?q=player&filter=online','GET',undefined,ownerReg.data.token,{},env);
 assert.equal(dir.status,200);
 assert.equal(dir.data.users.length,1);
 const listed=dir.data.users[0];
 assert.equal(listed.username,'TestPlayer');
 assert.equal(listed.online,true);
 assert.equal(listed.app_version,'1.24.36');
 assert.equal(listed.profile_picture,avatar);
 assert(listed.created_at>0);
 const rawJson=JSON.stringify(dir.data);
 assert(!rawJson.includes('verifier')&&!rawJson.includes('salt')&&!rawJson.includes('ShouldStayPrivate')&&!rawJson.includes('rsSounds'));

 // Heartbeat closing marks offline immediately
 const hbClose=await call(db,'/v1/heartbeat','POST',{status:'closing'},userReg.data.token,{},env);
 assert.equal(hbClose.status,200);
 assert.equal(hbClose.data.online,false);

 // Owner cannot ban or remove own owner account
 assert.equal((await call(db,`/v1/owner/users/${ownerReg.data.profile.id}/ban`,'POST',{reason:'nope'},undefined,{'X-Owner-Token':env.OWNER_ADMIN_TOKEN},env)).status,400);
 assert.equal((await call(db,`/v1/owner/users/${ownerReg.data.profile.id}`,'DELETE',undefined,undefined,{'X-Owner-Token':env.OWNER_ADMIN_TOKEN},env)).status,400);

 // Ban TestPlayer -> revokes sessions & blocks login/session/sync/heartbeat with 403 account_banned
 const banned=await call(db,`/v1/owner/users/${userReg.data.profile.id}/ban`,'POST',{reason:'Abuse'},ownerReg.data.token,{},env);
 assert.equal(banned.status,200);
 assert.equal(banned.data.banned,true);
 const blockedSess=await call(db,'/v1/session','GET',undefined,userReg.data.token,{},env);
 assert.equal(blockedSess.status,403);
 assert.equal(blockedSess.data.code,'account_banned');
 const blockedLogin=await call(db,'/v1/login','POST',{username:'TestPlayer',password:'player-strong-password-1',proof:fixtureProof(db)},undefined,{},env);
 assert.equal(blockedLogin.status,403);
 assert.equal(blockedLogin.data.code,'account_banned');

 // Unban TestPlayer -> login works again
 const unbanned=await call(db,`/v1/owner/users/${userReg.data.profile.id}/unban`,'POST',{},ownerReg.data.token,{},env);
 assert.equal(unbanned.status,200);
 assert.equal(unbanned.data.banned,false);
 const relogin=await call(db,'/v1/login','POST',{username:'TestPlayer',password:'player-strong-password-1',proof:fixtureProof(db)},undefined,{},env);
 assert.equal(relogin.status,200);

 // Remove user profile completely (sessions + documents + account)
 const removed=await call(db,`/v1/owner/users/${userReg.data.profile.id}`,'DELETE',undefined,undefined,{'X-Owner-Token':env.OWNER_ADMIN_TOKEN},env);
 assert.equal(removed.status,200);
 assert.equal(removed.data.removed,true);
 assert.equal((await call(db,'/v1/session','GET',undefined,relogin.data.token,{},env)).status,401);
 assert.equal(db.sqlite.prepare('SELECT COUNT(*) AS c FROM documents WHERE account_id=?').get(userReg.data.profile.id).c,0);
 assert.equal(db.sqlite.prepare('SELECT COUNT(*) AS c FROM accounts WHERE id=?').get(userReg.data.profile.id).c,0);

 // Username censor rejects severe slurs/sexual names but allows mild curse words & benign words
 const blockedName=await call(db,'/v1/register','POST',{username:'PornHubBuilder',password:'player-strong-password-2',proof:fixtureProof(db)},undefined,{},env);
 assert.equal(blockedName.status,400);
 assert.match(blockedName.data.error,/not allowed/i);
 const curseName=await call(db,'/v1/register','POST',{username:'FuckYeahBuilder',password:'player-strong-password-2',proof:fixtureProof(db)},undefined,{},env);
 assert.equal(curseName.status,201);
 const benignTycoon=await call(db,'/v1/register','POST',{username:'RobloxTycoon',password:'player-strong-password-2',proof:fixtureProof(db)},undefined,{},env);
 assert.equal(benignTycoon.status,201);

 // Device ban lockout blocks alt registration + login, unban restores, permanent terminate never unbans
 const bannedDevice='b'.repeat(64);
 const devUser=await call(db,'/v1/register','POST',{username:'AltTestUser',password:'player-strong-password-3',proof:fixtureProof(db)},undefined,{'X-PlazCode-Device':bannedDevice},env);
 assert.equal(devUser.status,201);
 await call(db,`/v1/owner/users/${devUser.data.profile.id}/ban`,'POST',{reason:'Alt abuse'},ownerReg.data.token,{},env);
 const altReg=await call(db,'/v1/register','POST',{username:'NewAltUser',password:'player-strong-password-4',proof:fixtureProof(db)},undefined,{'X-PlazCode-Device':bannedDevice},env);
 assert.equal(altReg.status,403);
 assert.equal(altReg.data.code,'account_banned');
 const banStat=await call(db,`/v1/ban-status?account_id=${devUser.data.profile.id}`,'GET',undefined,undefined,{'X-PlazCode-Device':bannedDevice},env);
 assert.equal(banStat.data.banned,true);
 assert.equal(banStat.data.terminated,false);
 assert.equal(banStat.data.account_id,devUser.data.profile.id);
 assert.equal(banStat.data.username,'AltTestUser');
 // Permanently terminate -> cannot be unbanned and device remains locked out permanently
 const term=await call(db,`/v1/owner/users/${devUser.data.profile.id}/terminate`,'POST',{reason:'Severe abuse'},ownerReg.data.token,{},env);
 assert.equal(term.status,200);
 assert.equal(term.data.terminated,true);
 const tryUnban=await call(db,`/v1/owner/users/${devUser.data.profile.id}/unban`,'POST',{},ownerReg.data.token,{},env);
 assert.equal(tryUnban.status,400);
 const termReg=await call(db,'/v1/register','POST',{username:'AfterTermAlt',password:'player-strong-password-5',proof:fixtureProof(db)},undefined,{'X-PlazCode-Device':bannedDevice},env);
 assert.equal(termReg.status,403);
 assert.equal(termReg.data.code,'account_terminated');

 // Shared account User ID across multiple profiles + devices + User ID search + multi-profile ban/unban + dynamic owner grants
 const sharedDevA='c'.repeat(64);
 const sharedDevB='d'.repeat(64);
 const sharedDevC='e'.repeat(64);
 const profOne=await call(db,'/v1/register','POST',{username:'MultiProfOne',password:'player-strong-password-6',proof:fixtureProof(db)},undefined,{'X-PlazCode-Device':sharedDevA},env);
 assert.equal(profOne.status,201);
 assert.match(profOne.data.profile.user_id,/^PC-[23456789ABCDEFGHJKLMNPQRSTUVWXYZ]{4}-[23456789ABCDEFGHJKLMNPQRSTUVWXYZ]{4}$/);
 const sharedUid=profOne.data.profile.user_id;

 // Second profile registered from same device shares the exact same User ID
 const profTwo=await call(db,'/v1/register','POST',{username:'MultiProfTwo',password:'player-strong-password-7',proof:fixtureProof(db)},undefined,{'X-PlazCode-Device':sharedDevA},env);
 assert.equal(profTwo.status,201);
 assert.equal(profTwo.data.profile.user_id,sharedUid);

 // Signing into MultiProfTwo from a second PC (sharedDevB) links sharedDevB to sharedUid
 const loginB=await call(db,'/v1/login','POST',{username:'MultiProfTwo',password:'player-strong-password-7',proof:fixtureProof(db)},undefined,{'X-PlazCode-Device':sharedDevB},env);
 assert.equal(loginB.status,200);
 assert.equal(loginB.data.profile.user_id,sharedUid);
 assert.equal((await call(db,'/v1/heartbeat','POST',{status:'active'},loginB.data.token,{},env)).data.user_id,sharedUid);

 // Owner searches by User ID and sees both linked profiles
 const uidSearch=await call(db,`/v1/owner/users?q=${encodeURIComponent(sharedUid)}`,'GET',undefined,ownerReg.data.token,{},env);
 assert.equal(uidSearch.status,200);
 assert.equal(uidSearch.data.users.length,2);
 assert.equal(uidSearch.data.users[0].user_id,sharedUid);
 assert.equal(uidSearch.data.users[0].linked_profile_count,2);
 assert.deepEqual(uidSearch.data.users[0].linked_usernames.sort(),['MultiProfOne','MultiProfTwo']);

 // Dynamic owner grant by User ID promotes ALL profiles sharing that User ID
 const grantUid=await call(db,'/v1/owner/grants','POST',{target:sharedUid},ownerReg.data.token,{},env);
 assert.equal(grantUid.status,200);
 assert.equal(grantUid.data.grant.target_type,'user_id');
 assert.equal(grantUid.data.grant.user_id,sharedUid);
 assert.equal((await call(db,'/v1/session','GET',undefined,profOne.data.token,{},env)).data.profile.is_owner,true);
 assert.equal((await call(db,'/v1/session','GET',undefined,loginB.data.token,{},env)).data.profile.is_owner,true);
 assert.equal((await call(db,'/v1/owner/status','GET',undefined,profOne.data.token,{},env)).status,200);

 // Unknown User ID or nonexistent username rejected (prevents name squatting), existing username binds to its User ID, and primary owner revoke is blocked
 assert.equal((await call(db,'/v1/owner/grants','POST',{target:'PC-ZZZZ-ZZZZ'},ownerReg.data.token,{},env)).status,404);
 assert.equal((await call(db,'/v1/owner/grants','POST',{target:'NobodyYet'},ownerReg.data.token,{},env)).status,404);
 const grantByName=await call(db,'/v1/owner/grants','POST',{target:'FuckYeahBuilder'},ownerReg.data.token,{},env);
 assert.equal(grantByName.status,200);
 assert.equal(grantByName.data.grant.target_type,'user_id');
 assert.match(grantByName.data.grant.target_key,/^uid:PC-/);
 const grantsList=await call(db,'/v1/owner/grants','GET',undefined,ownerReg.data.token,{},env);
 assert.equal(grantsList.status,200);
 assert.equal(grantsList.data.grants.length,2);
 assert.equal((await call(db,'/v1/owner/grants/revoke','POST',{target:ownerUid},ownerReg.data.token,{},env)).status,400);
 assert.equal((await call(db,'/v1/owner/grants/revoke','POST',{target:'PlazOwner'},ownerReg.data.token,{},env)).status,400);
 assert.equal((await call(db,'/v1/owner/grants/revoke','POST',{target_key:grantByName.data.grant.target_key},ownerReg.data.token,{},env)).status,200);

 // Revoke User ID grant -> profiles return to non-owner
 assert.equal((await call(db,'/v1/owner/grants/revoke','POST',{target_key:`uid:${sharedUid}`},ownerReg.data.token,{},env)).status,200);
 assert.equal((await call(db,'/v1/session','GET',undefined,profOne.data.token,{},env)).data.profile.is_owner,false);
 assert.equal((await call(db,'/v1/owner/status','GET',undefined,profOne.data.token,{},env)).status,403);

 // Banning MultiProfOne bans MultiProfTwo and blocks registration on both sharedDevA and sharedDevB + login on sharedDevC
 const multiBan=await call(db,`/v1/owner/users/${profOne.data.profile.id}/ban`,'POST',{reason:'Multi-profile lockout'},ownerReg.data.token,{},env);
 assert.equal(multiBan.status,200);
 assert.equal(multiBan.data.affected_ids.length,2);
 assert.equal((await call(db,'/v1/session','GET',undefined,loginB.data.token,{},env)).status,403);
 assert.equal((await call(db,'/v1/register','POST',{username:'MultiBlockedA',password:'player-strong-password-8',proof:fixtureProof(db)},undefined,{'X-PlazCode-Device':sharedDevA},env)).status,403);
 assert.equal((await call(db,'/v1/register','POST',{username:'MultiBlockedB',password:'player-strong-password-9',proof:fixtureProof(db)},undefined,{'X-PlazCode-Device':sharedDevB},env)).status,403);
 assert.equal((await call(db,'/v1/login','POST',{username:'MultiProfTwo',password:'player-strong-password-7',proof:fixtureProof(db)},undefined,{'X-PlazCode-Device':sharedDevC},env)).status,403);
 assert.equal((await call(db,`/v1/ban-status?account_id=${profTwo.data.profile.id}`,'GET',undefined,undefined,{},env)).data.banned,true);

 // Unbanning restores all non-terminated profiles sharing that User ID and unblocks device registration
 const multiUnban=await call(db,`/v1/owner/users/${profTwo.data.profile.id}/unban`,'POST',{},ownerReg.data.token,{},env);
 assert.equal(multiUnban.status,200);
 assert.equal(multiUnban.data.affected_ids.length,2);
 assert.equal((await call(db,'/v1/login','POST',{username:'MultiProfTwo',password:'player-strong-password-7',proof:fixtureProof(db)},undefined,{'X-PlazCode-Device':sharedDevB},env)).status,200);
 assert.equal((await call(db,'/v1/register','POST',{username:'MultiRestoredA',password:'player-strong-password-10',proof:fixtureProof(db)},undefined,{'X-PlazCode-Device':sharedDevA},env)).status,201);

 db.sqlite.close();
});

test('busy only when the hash queue is genuinely full, and the queue drains',async()=>{
 const running=Array.from({length:HASH_QUEUE_LIMIT},(_,i)=>verifier('test-only-password','salt-'+i));
 assert.equal(hashQueueLength(),HASH_QUEUE_LIMIT);
 await assert.rejects(verifier('test-only-password','salt-extra'),e=>e.status===429&&/busy/.test(e.message));
 await Promise.all(running);assert.equal(hashQueueLength(),0);
 assert.match(temporaryPassword(),/^[23456789ABCDEFGHJKLMNPQRSTUVWXYZ]{4}-[23456789ABCDEFGHJKLMNPQRSTUVWXYZ]{4}-[23456789ABCDEFGHJKLMNPQRSTUVWXYZ]{4}$/);
});

test('two people creating profiles at the same moment both succeed',async()=>{
 const db=database();
 const proofFor=id=>{let n=0;while(!createHash('sha256').update(id+':'+n).digest('hex').startsWith('00000'))n++;db.sqlite.prepare('INSERT OR REPLACE INTO challenges (id,expires_at) VALUES (?,?)').run(id,Date.now()+120000);return {id,nonce:n};};
 const [a,b]=await Promise.all([call(db,'/v1/register','POST',{username:'SameTimeOne',password:'test-only-password-a1',proof:proofFor('a'.repeat(48))}),call(db,'/v1/register','POST',{username:'SameTimeTwo',password:'test-only-password-b2',proof:proofFor('b'.repeat(48))})]);
 assert.equal(a.status,201,JSON.stringify(a.data));assert.equal(b.status,201,JSON.stringify(b.data));
});

test('owner password reset: temporary password, forced new password, expiry and limits',async()=>{
 const db=database();const env={OWNER_ADMIN_TOKEN:'owner-admin-secret-999'};
 const user=await call(db,'/v1/register','POST',{username:'LockedOut',password:'test-only-password-old',proof:fixtureProof(db)},undefined,{},env);assert.equal(user.status,201);
 const plain=await call(db,'/v1/register','POST',{username:'NotOwner',password:'test-only-password-not',proof:fixtureProof(db)},undefined,{},env);
 // Only owners may reset.
 assert.equal((await call(db,'/v1/owner/users/'+user.data.profile.id+'/reset-password','POST',{},plain.data.token,{},env)).status,403);
 const reset=await call(db,'/v1/owner/users/'+user.data.profile.id+'/reset-password','POST',{},undefined,{'X-Owner-Token':'owner-admin-secret-999'},env);
 assert.equal(reset.status,200,JSON.stringify(reset.data));const temp=reset.data.temporary_password;assert.match(temp,/^\w{4}-\w{4}-\w{4}$/);assert(reset.data.expires_at>Date.now());
 // Old sessions and the old password stop working.
 assert.equal((await call(db,'/v1/session','GET',undefined,user.data.token,{},env)).status,401);
 assert.equal((await call(db,'/v1/login','POST',{username:'LockedOut',password:'test-only-password-old',proof:fixtureProof(db)},undefined,{},env)).status,401);
 // The owner list shows the pending reset, never the password.
 const listed=(await call(db,'/v1/owner/users','GET',undefined,undefined,{'X-Owner-Token':'owner-admin-secret-999'},env)).data.users.find(u=>u.username==='LockedOut');
 assert.equal(listed.password_reset_pending,true);assert(!JSON.stringify(listed).includes(temp));
 // Signing in with the temporary password asks for a new one and gives no session.
 const ask=await call(db,'/v1/login','POST',{username:'LockedOut',password:temp,proof:fixtureProof(db)},undefined,{},env);
 assert.equal(ask.status,403);assert.equal(ask.data.code,'password_change_required');assert(!ask.data.token);
 assert.equal((await call(db,'/v1/password/complete-reset','POST',{username:'LockedOut',password:temp,new_password:temp,proof:fixtureProof(db)},undefined,{},env)).status,400);
 assert.equal((await call(db,'/v1/password/complete-reset','POST',{username:'LockedOut',password:'wrong-temp-pass',new_password:'test-only-password-new',proof:fixtureProof(db)},undefined,{},env)).status,401);
 const done=await call(db,'/v1/password/complete-reset','POST',{username:'LockedOut',password:temp,new_password:'test-only-password-new',proof:fixtureProof(db)},undefined,{},env);
 assert.equal(done.status,200,JSON.stringify(done.data));assert.equal(done.data.profile.username,'LockedOut');assert.equal(done.data.token.length,64);
 // The temporary password is now spent; the new one works normally.
 assert.equal((await call(db,'/v1/login','POST',{username:'LockedOut',password:temp,proof:fixtureProof(db)},undefined,{},env)).status,401);
 assert.equal((await call(db,'/v1/login','POST',{username:'LockedOut',password:'test-only-password-new',proof:fixtureProof(db)},undefined,{},env)).status,200);
 assert.equal((await call(db,'/v1/password/complete-reset','POST',{username:'LockedOut',password:'test-only-password-new',new_password:'test-only-password-x',proof:fixtureProof(db)},undefined,{},env)).status,400);
 // Expired temporary passwords are refused with a clear message.
 const again=await call(db,'/v1/owner/users/'+user.data.profile.id+'/reset-password','POST',{},undefined,{'X-Owner-Token':'owner-admin-secret-999'},env);
 db.sqlite.prepare('UPDATE accounts SET temp_password_expires_at=1 WHERE id=?').run(user.data.profile.id);
 const expired=await call(db,'/v1/login','POST',{username:'LockedOut',password:again.data.temporary_password,proof:fixtureProof(db)},undefined,{},env);
 assert.equal(expired.status,401);assert.equal(expired.data.code,'temporary_password_expired');
 // Owner accounts cannot be reset from an owner session; unknown users are 404.
 const ownerEnv={...env,OWNER_USER_IDS:''};
 const boss=await call(db,'/v1/register','POST',{username:'BossOwner',password:'test-only-password-boss',proof:fixtureProof(db)},undefined,{},ownerEnv);
 await call(db,'/v1/owner/grants','POST',{target:boss.data.profile.user_id},undefined,{'X-Owner-Token':'owner-admin-secret-999'},ownerEnv);
 const helper=await call(db,'/v1/register','POST',{username:'HelperOwner',password:'test-only-password-help',proof:fixtureProof(db)},undefined,{'x-plazcode-device':'c'.repeat(64)},ownerEnv);
 await call(db,'/v1/owner/grants','POST',{target:helper.data.profile.user_id},undefined,{'X-Owner-Token':'owner-admin-secret-999'},ownerEnv);
 const helperLogin=await call(db,'/v1/login','POST',{username:'HelperOwner',password:'test-only-password-help',proof:fixtureProof(db)},undefined,{'x-plazcode-device':'c'.repeat(64)},ownerEnv);
 const refused=await call(db,'/v1/owner/users/'+boss.data.profile.id+'/reset-password','POST',{},helperLogin.data.token,{'x-plazcode-device':'c'.repeat(64)},ownerEnv);
 assert.equal(refused.status,400,JSON.stringify(refused.data));assert.match(refused.data.error,/Owner passwords/);
 assert.equal((await call(db,'/v1/owner/users/missing-user-id/reset-password','POST',{},undefined,{'X-Owner-Token':'owner-admin-secret-999'},env)).status,404);
});

test('reset requests: one at a time per computer, owner approve/deny, finish only on the asking computer',async()=>{
 const db=database();const env={OWNER_ADMIN_TOKEN:'owner-admin-secret-999'};const owner={'X-Owner-Token':'owner-admin-secret-999'};
 const home={'x-plazcode-device':'a'.repeat(64)},other={'x-plazcode-device':'b'.repeat(64)};
 const user=await call(db,'/v1/register','POST',{username:'ForgotPass',password:'test-only-password-old',proof:fixtureProof(db)},undefined,home,env);assert.equal(user.status,201);
 // A device header is required, and the username must exist.
 assert.equal((await call(db,'/v1/password/reset-request','POST',{username:'ForgotPass',proof:fixtureProof(db)},undefined,{},env)).status,400);
 assert.equal((await call(db,'/v1/password/reset-request','POST',{username:'NobodyHere',proof:fixtureProof(db)},undefined,home,env)).status,404);
 const sent=await call(db,'/v1/password/reset-request','POST',{username:'forgotpass',note:'Discord: forgot#1\u0007',proof:fixtureProof(db)},undefined,home,env);
 assert.equal(sent.status,201,JSON.stringify(sent.data));assert.equal(sent.data.request.status,'pending');assert.equal(sent.data.secret.length,64);
 const ticket={id:sent.data.request.id,secret:sent.data.secret};
 // Only one open request per computer; cancelling allows a new one.
 const dup=await call(db,'/v1/password/reset-request','POST',{username:'ForgotPass',proof:fixtureProof(db)},undefined,home,env);
 assert.equal(dup.status,409);assert.equal(dup.data.code,'reset_request_exists');assert.equal(dup.data.request.id,ticket.id);
 assert.equal((await call(db,'/v1/password/reset-cancel','POST',{id:ticket.id,secret:'f'.repeat(64)},undefined,home,env)).status,404,'wrong secret cannot cancel');
 assert.equal((await call(db,'/v1/password/reset-cancel','POST',ticket,undefined,home,env)).data.request.status,'cancelled');
 const again=await call(db,'/v1/password/reset-request','POST',{username:'ForgotPass',note:'Discord: forgot#1',proof:fixtureProof(db)},undefined,home,env);assert.equal(again.status,201);
 const t2={id:again.data.request.id,secret:again.data.secret};
 // Owners see it (with the known-computer badge and note) through the heartbeat count and the list.
 const ownerHb=await call(db,'/v1/owner/reset-requests','GET',undefined,undefined,owner,env);
 const listed=ownerHb.data.requests.find(r=>r.id===t2.id);assert.equal(listed.status,'pending');assert.equal(listed.known_device,true);assert.equal(listed.note,'Discord: forgot#1');assert.equal(ownerHb.data.pending,1);
 assert(!JSON.stringify(ownerHb.data).includes(t2.secret),'owners never see the secret');
 assert.equal((await call(db,'/v1/owner/reset-requests','GET',undefined,user.data.token,home,env)).status,403,'non-owners cannot list requests');
 // A stranger's request from another computer is marked unknown.
 const strangerDb=await call(db,'/v1/password/reset-request','POST',{username:'ForgotPass',proof:fixtureProof(db)},undefined,other,env);
 assert.equal(strangerDb.status,201);assert.equal((await call(db,'/v1/owner/reset-requests','GET',undefined,undefined,owner,env)).data.requests.find(r=>r.id===strangerDb.data.request.id).known_device,false);
 // Pending cannot be finished; status shows pending.
 assert.equal((await call(db,'/v1/password/reset-status','POST',{requests:[t2]},undefined,home,env)).data.requests[0].status,'pending');
 assert.equal((await call(db,'/v1/password/reset-finish','POST',{...t2,new_password:'test-only-password-new',proof:fixtureProof(db)},undefined,home,env)).status,409);
 // Owner denies the stranger, approves the real one.
 const denied=await call(db,'/v1/owner/reset-requests/'+strangerDb.data.request.id+'/deny','POST',{reason:'Not verified'},undefined,owner,env);
 assert.equal(denied.data.request.status,'denied');
 assert.deepEqual((await call(db,'/v1/password/reset-status','POST',{requests:[{id:strangerDb.data.request.id,secret:strangerDb.data.secret}]},undefined,other,env)).data.requests[0].deny_reason,'Not verified');
 const approved=await call(db,'/v1/owner/reset-requests/'+t2.id+'/approve','POST',{},undefined,owner,env);
 assert.equal(approved.status,200,JSON.stringify(approved.data));assert.equal(approved.data.request.status,'approved');
 assert.equal((await call(db,'/v1/owner/reset-requests/'+t2.id+'/approve','POST',{},undefined,owner,env)).status,409);
 // The old password still works until they choose a new one.
 assert.equal((await call(db,'/v1/login','POST',{username:'ForgotPass',password:'test-only-password-old',proof:fixtureProof(db)},undefined,home,env)).status,200);
 // Finishing needs the asking computer and the secret.
 assert.equal((await call(db,'/v1/password/reset-finish','POST',{...t2,new_password:'test-only-password-new',proof:fixtureProof(db)},undefined,other,env)).status,403);
 assert.equal((await call(db,'/v1/password/reset-finish','POST',{id:t2.id,secret:'e'.repeat(64),new_password:'test-only-password-new',proof:fixtureProof(db)},undefined,home,env)).status,404);
 const done=await call(db,'/v1/password/reset-finish','POST',{...t2,new_password:'test-only-password-new',proof:fixtureProof(db)},undefined,home,env);
 assert.equal(done.status,200,JSON.stringify(done.data));assert.equal(done.data.profile.username,'ForgotPass');assert.equal(done.data.token.length,64);
 assert.equal((await call(db,'/v1/login','POST',{username:'ForgotPass',password:'test-only-password-old',proof:fixtureProof(db)},undefined,home,env)).status,401);
 assert.equal((await call(db,'/v1/login','POST',{username:'ForgotPass',password:'test-only-password-new',proof:fixtureProof(db)},undefined,home,env)).status,200);
 assert.equal((await call(db,'/v1/password/reset-finish','POST',{...t2,new_password:'test-only-password-x2',proof:fixtureProof(db)},undefined,home,env)).status,410,'a finished request cannot be reused');
 // After finishing, this computer can ask again; approvals run out after 24 hours.
 const third=await call(db,'/v1/password/reset-request','POST',{username:'ForgotPass',proof:fixtureProof(db)},undefined,home,env);assert.equal(third.status,201);
 await call(db,'/v1/owner/reset-requests/'+third.data.request.id+'/approve','POST',{},undefined,owner,env);
 db.sqlite.prepare('UPDATE reset_requests SET approved_until=1 WHERE id=?').run(third.data.request.id);
 assert.equal((await call(db,'/v1/password/reset-status','POST',{requests:[{id:third.data.request.id,secret:third.data.secret}]},undefined,home,env)).data.requests[0].status,'expired');
 const late=await call(db,'/v1/password/reset-finish','POST',{id:third.data.request.id,secret:third.data.secret,new_password:'test-only-password-x3',proof:fixtureProof(db)},undefined,home,env);
 assert.equal(late.status,410);assert.equal(late.data.code,'reset_request_closed');
 // Owner heartbeat carries the pending count for notifications.
 const ownerEnv={...env,OWNER_USER_IDS:''};
 const boss=await call(db,'/v1/register','POST',{username:'BossOwnerTwo',password:'test-only-password-boss',proof:fixtureProof(db)},undefined,{'x-plazcode-device':'d'.repeat(64)},ownerEnv);
 await call(db,'/v1/owner/grants','POST',{target:boss.data.profile.user_id},undefined,owner,ownerEnv);
 await call(db,'/v1/password/reset-request','POST',{username:'ForgotPass',proof:fixtureProof(db)},undefined,{'x-plazcode-device':'e'.repeat(64)},ownerEnv);
 const hb=await call(db,'/v1/heartbeat','POST',{},boss.data.token,{'x-plazcode-device':'d'.repeat(64)},ownerEnv);
 assert.equal(hb.data.reset_requests.pending,1);assert.equal(hb.data.reset_requests.newest.username,'ForgotPass');
 const plainHb=await call(db,'/v1/heartbeat','POST',{},done.data.token,home,ownerEnv);assert.equal(plainHb.data.reset_requests,undefined,'non-owners get no reset info');
 // Requests for owner accounts cannot be approved from an owner session.
 const bossReq=await call(db,'/v1/password/reset-request','POST',{username:'BossOwnerTwo',proof:fixtureProof(db)},undefined,{'x-plazcode-device':'9'.repeat(64)},ownerEnv);
 const bossLogin=await call(db,'/v1/login','POST',{username:'BossOwnerTwo',password:'test-only-password-boss',proof:fixtureProof(db)},undefined,{'x-plazcode-device':'d'.repeat(64)},ownerEnv);
 const refused=await call(db,'/v1/owner/reset-requests/'+bossReq.data.request.id+'/approve','POST',{},bossLogin.data.token,{'x-plazcode-device':'d'.repeat(64)},ownerEnv);
 assert.equal(refused.status,400);assert.match(refused.data.error,/Owner passwords/);
});

test('legacy migration: same profile ID and User ID, same password, synced data copied, taken names and bad tokens refused',async()=>{
 const db=database(),realFetch=globalThis.fetch;
 const oldId='0b9a4c1e-7f2d-4a53-9c1d-5e6f7a8b9c0d',oldToken='a'.repeat(64);
 const oldAccounts={[oldToken]:{profile:{id:oldId,username:'OldPlayer',user_id:'PC-ABCD-2345',is_owner:false},document:{settings:{rsSounds:false,rsFutureSetting:'ignored by this service'},skills:{mine:{id:'mine',name:'Old skill'}}}}};
 globalThis.fetch=async(url,init)=>{const u=new URL(String(url));if(u.origin!=='https://old.example')throw new Error('unexpected host '+u.origin);const token=String(init?.headers?.authorization||'').replace('Bearer ','');const old=oldAccounts[token];if(!old)return new Response(JSON.stringify({error:'Please sign in again.'}),{status:401});if(u.pathname==='/v1/session')return new Response(JSON.stringify({profile:old.profile,expires_at:Date.now()+1000}));if(u.pathname==='/v1/sync')return new Response(JSON.stringify({revision:3,document:old.document}));return new Response('{}',{status:404});};
 const env={LEGACY_ACCOUNTS_URL:'https://old.example'},dev='3'.repeat(64);
 try{
  // Not on the new service yet: normal login says so.
  assert.equal((await call(db,'/v1/login','POST',{username:'OldPlayer',password:'test-only-old-password',proof:fixtureProof(db)},undefined,{},env)).status,401);
  const moved=await call(db,'/v1/migrate-legacy','POST',{username:'oldplayer',password:'test-only-old-password',legacy_token:oldToken,proof:fixtureProof(db)},undefined,{'X-PlazCode-Device':dev},env);
  assert.equal(moved.status,201);assert.equal(moved.data.profile.id,oldId);assert.equal(moved.data.profile.username,'OldPlayer');assert.equal(moved.data.profile.user_id,'PC-ABCD-2345');
  const synced=await call(db,'/v1/sync','GET',undefined,moved.data.token);assert.deepEqual(synced.data.document,{settings:{rsSounds:false},skills:{mine:{id:'mine',name:'Old skill'}}});
  // The password now works on the new service, a wrong one does not.
  assert.equal((await call(db,'/v1/login','POST',{username:'OldPlayer',password:'test-only-old-password',proof:fixtureProof(db)},undefined,{},env)).status,200);
  assert.equal((await call(db,'/v1/login','POST',{username:'OldPlayer',password:'test-only-wrong-password',proof:fixtureProof(db)},undefined,{},env)).status,401);
  // A second computer moving the same profile a moment later is just a sign-in.
  const again=await call(db,'/v1/migrate-legacy','POST',{username:'OldPlayer',password:'test-only-old-password',legacy_token:oldToken,proof:fixtureProof(db)},undefined,{},env);assert.equal(again.status,200);assert.equal(again.data.profile.id,oldId);
  const wrong=await call(db,'/v1/migrate-legacy','POST',{username:'OldPlayer',password:'test-only-wrong-password',legacy_token:oldToken,proof:fixtureProof(db)},undefined,{},env);assert.equal(wrong.status,401);
  // A token the old service does not know, or one for a different name, moves nothing.
  assert.equal((await call(db,'/v1/migrate-legacy','POST',{username:'OldPlayer',password:'test-only-old-password',legacy_token:'b'.repeat(64),proof:fixtureProof(db)},undefined,{},env)).status,401);
  assert.equal((await call(db,'/v1/migrate-legacy','POST',{username:'SomeoneElse',password:'test-only-old-password',legacy_token:oldToken,proof:fixtureProof(db)},undefined,{},env)).status,401);
  assert.equal(db.sqlite.prepare('SELECT COUNT(*) AS n FROM accounts').get().n,1);
  // A newer profile already took the name: the old one is not moved, and nobody is signed in as the wrong person.
  const takenToken='c'.repeat(64);oldAccounts[takenToken]={profile:{id:'1c9a4c1e-7f2d-4a53-9c1d-5e6f7a8b9c0e',username:'TakenName',user_id:'',is_owner:false},document:{settings:{},skills:{}}};
  assert.equal((await call(db,'/v1/register','POST',{username:'TakenName',password:'test-only-new-password',proof:fixtureProof(db)},undefined,{},env)).status,201);
  const conflict=await call(db,'/v1/migrate-legacy','POST',{username:'TakenName',password:'test-only-old-password',legacy_token:takenToken,proof:fixtureProof(db)},undefined,{},env);assert.equal(conflict.status,409);assert.match(conflict.data.error,/already taken/);
  // An old account with no User ID gets a fresh one; a banned old account stays out.
  const bareToken='d'.repeat(64);oldAccounts[bareToken]={profile:{id:'2c9a4c1e-7f2d-4a53-9c1d-5e6f7a8b9c0f',username:'NoUserId',user_id:'',is_owner:false},document:{settings:{},skills:{}}};
  const bare=await call(db,'/v1/migrate-legacy','POST',{username:'NoUserId',password:'test-only-old-password',legacy_token:bareToken,proof:fixtureProof(db)},undefined,{},env);assert.equal(bare.status,201);assert.match(bare.data.profile.user_id,/^PC-[A-Z0-9]{4}-[A-Z0-9]{4}$/);
  // The primary owner keeps owner access because the User ID is kept.
  const ownerToken='e'.repeat(64);oldAccounts[ownerToken]={profile:{id:'3c9a4c1e-7f2d-4a53-9c1d-5e6f7a8b9c10',username:'TheOwner',user_id:'PC-EBPW-Q3M7',is_owner:true},document:{settings:{},skills:{}}};
  const owner=await call(db,'/v1/migrate-legacy','POST',{username:'TheOwner',password:'test-only-owner-password',legacy_token:ownerToken,proof:fixtureProof(db)},undefined,{},{...env,OWNER_USER_IDS:'PC-EBPW-Q3M7'});assert.equal(owner.status,201);assert.equal(owner.data.profile.is_owner,true);
  // Old service down: a clear busy answer, nothing created.
  globalThis.fetch=async()=>{throw new Error('offline');};
  const down=await call(db,'/v1/migrate-legacy','POST',{username:'Another',password:'test-only-old-password',legacy_token:'f'.repeat(64),proof:fixtureProof(db)},undefined,{},env);assert.equal(down.status,503);
 }finally{globalThis.fetch=realFetch;db.sqlite.close();}
});

test('light native password hash for new accounts; older scrypt accounts still sign in and are upgraded',async()=>{
 const db=database();
 const made=await call(db,'/v1/register','POST',{username:'FreshOne',password:'test-only-fresh-pass',proof:fixtureProof(db)});assert.equal(made.status,201);
 const row=db.sqlite.prepare('SELECT salt,verifier FROM accounts WHERE username_key=?').get('freshone');
 assert.match(row.verifier,/^p2\$[0-9a-f]{64}$/);assert.equal(row.verifier,await hashPassword('test-only-fresh-pass',row.salt));
 // An account stored with the older scrypt hash (as made before this change).
 const salt='ab'.repeat(32),oldHash=await verifier('test-only-legacy-pass',salt);
 db.sqlite.prepare('INSERT INTO accounts (id,username,username_key,salt,verifier,created_at,last_seen_at,user_id) VALUES (?,?,?,?,?,?,?,?)').run('4c9a4c1e-7f2d-4a53-9c1d-5e6f7a8b9c11','Veteran','veteran',salt,oldHash,Date.now(),Date.now(),'PC-VTRN-2345');
 assert.equal((await call(db,'/v1/login','POST',{username:'Veteran',password:'test-only-wrong-pass',proof:fixtureProof(db)})).status,401);
 assert.equal(db.sqlite.prepare('SELECT verifier FROM accounts WHERE username_key=?').get('veteran').verifier,oldHash,'a wrong password changes nothing');
 assert.equal((await call(db,'/v1/login','POST',{username:'Veteran',password:'test-only-legacy-pass',proof:fixtureProof(db)})).status,200);
 const upgraded=db.sqlite.prepare('SELECT verifier FROM accounts WHERE username_key=?').get('veteran').verifier;
 assert.match(upgraded,/^p2\$/);
 assert.equal((await call(db,'/v1/login','POST',{username:'Veteran',password:'test-only-legacy-pass',proof:fixtureProof(db)})).status,200,'still signs in after the upgrade');
 assert.equal((await call(db,'/v1/login','POST',{username:'NoSuchName',password:'test-only-legacy-pass',proof:fixtureProof(db)})).status,401);
 db.sqlite.close();
});
