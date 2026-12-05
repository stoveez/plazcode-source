use std::{env, path::PathBuf};

fn windows_icon(root: &std::path::Path) {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") { return; }
    assert_eq!(env::var("CARGO_CFG_TARGET_ENV").unwrap(), "msvc", "Windows release requires the Microsoft resource compiler");
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let icon = root.join("assets/plazcode.ico");
    let rc_file = output.join("plazcode.rc");
    let resource = output.join("plazcode.res");
    let escaped = icon.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"");
    let version=env::var("CARGO_PKG_VERSION").unwrap();
    let mut components=version.split('.').map(|s|s.parse::<u16>().expect("numeric release version")).collect::<Vec<_>>();
    while components.len()<4 {components.push(0);}
    let numbers=components.iter().map(u16::to_string).collect::<Vec<_>>().join(",");
    // 1.24.23 antivirus fix: a real application manifest (runs as the normal user, declares the
    // Windows versions it supports) plus company and copyright details. Unsigned programs without
    // these look more like malware to scanners; nothing here changes how PlazCode runs.
    let dotted=components.iter().map(u16::to_string).collect::<Vec<_>>().join(".");
    let manifest=output.join("plazcode.manifest");
    std::fs::write(&manifest,format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="PlazCode.Desktop" version="{dotted}" processorArchitecture="*"/>
  <description>PlazCode desktop agent</description>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}}"/>
      <supportedOS Id="{{1f676c76-80e1-4239-95bb-83d0f6d0da78}}"/>
      <supportedOS Id="{{4a2f28e3-53b9-4441-ba9c-d69d4a4a6e38}}"/>
      <supportedOS Id="{{35138b9a-5d96-4fbd-8e2d-a2440225f93a}}"/>
    </application>
  </compatibility>
</assembly>
"#)).expect("write PlazCode application manifest");
    let manifest_path=manifest.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"");
    let script=format!(r#"1 ICON "{escaped}"
1 24 "{manifest_path}"
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
BEGIN
 BLOCK "StringFileInfo"
 BEGIN
  BLOCK "040904B0"
  BEGIN
   VALUE "CompanyName", "PlazCode\0"
   VALUE "FileDescription", "PlazCode desktop agent\0"
   VALUE "FileVersion", "{version}\0"
   VALUE "InternalName", "PlazCode\0"
   VALUE "LegalCopyright", "Copyright (C) 2026 PlazCode\0"
   VALUE "OriginalFilename", "PlazCode.exe\0"
   VALUE "ProductName", "PlazCode\0"
   VALUE "ProductVersion", "{version}\0"
  END
 END
 BLOCK "VarFileInfo"
 BEGIN
  VALUE "Translation", 0x0409, 1200
 END
END
"#);
    std::fs::write(&rc_file,script).expect("write PlazCode resource script");
    let compiler = env::var_os("RC").map(PathBuf::from).or_else(|| {
        let base = PathBuf::from(env::var_os("ProgramFiles(x86)")?).join("Windows Kits/10/bin");
        let mut versions: Vec<_> = std::fs::read_dir(base).ok()?.filter_map(Result::ok)
            .map(|entry| entry.path().join("x64/rc.exe")).filter(|path| path.is_file()).collect();
        versions.sort(); versions.pop()
    }).unwrap_or_else(|| PathBuf::from("rc.exe"));
    let status = std::process::Command::new(compiler).arg("/nologo").arg("/fo").arg(&resource).arg(&rc_file)
        .status().expect("Microsoft resource compiler is required to embed the PlazCode icon");
    assert!(status.success(), "Could not embed the PlazCode application icon");
    println!("cargo:rustc-link-arg-bin=PlazCode={}", resource.display());
}

fn main() {
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let profile=env::var("PROFILE").unwrap_or_default();
    let channel=env::var("PLAZCODE_PROTECTION_CHANNEL").unwrap_or_else(|_| "release".into());
    let pinned=std::fs::read_to_string(root.join("../release-public-key.hex")).expect("release public key file");
    let public=if channel=="validation" {env::var("PLAZCODE_RELEASE_PUBLIC_KEY").unwrap_or_default()} else {pinned.trim().to_owned()};
    assert!(matches!(channel.as_str(),"release"|"validation"), "invalid protection channel");
    if profile=="release" {assert!(public.len()==64 && public.bytes().all(|c|c.is_ascii_hexdigit()), "Configure the production release public key, or use an explicit validation key for non-production checks");}
    println!("cargo:rustc-env=PLAZCODE_RELEASE_PUBLIC_KEY={public}");
    println!("cargo:rustc-env=PLAZCODE_PROTECTION_CHANNEL={channel}");
    println!("cargo:rerun-if-changed=../release-public-key.hex");
    println!("cargo:rerun-if-env-changed=PLAZCODE_RELEASE_PUBLIC_KEY");
    println!("cargo:rerun-if-env-changed=PLAZCODE_PROTECTION_CHANNEL");
    println!("cargo:rerun-if-env-changed=PLAZCODE_RELEASE_VARIANT");
    let successor_path = root.join("../successor-public-key.hex");
    println!("cargo:rerun-if-changed=../successor-public-key.hex");
    let text = std::fs::read_to_string(successor_path).expect("successor public key configuration");
    let successor = text.strip_suffix('\n').unwrap_or(&text);
    if !successor.is_empty() || (profile == "release" && channel == "release") {
        assert!(successor.len() == 64 && successor.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            && successor != "0".repeat(64) && !successor.eq_ignore_ascii_case(pinned.trim()),
            "Bridge requires a distinct reviewed successor public key in lowercase hex");
        let encoded: [u8; 32] = std::array::from_fn(|i| u8::from_str_radix(&successor[i*2..i*2+2], 16).unwrap());
        let compressed = curve25519_dalek::edwards::CompressedEdwardsY(encoded);
        let point = compressed.decompress().expect("Successor is not an Ed25519 point");
        assert!(point.compress() == compressed && !point.is_small_order() && point.is_torsion_free(),
            "Successor must be a canonical prime-order Ed25519 public key");
    }
    println!("cargo:rustc-env=PLAZCODE_BRIDGE_SUCCESSOR={successor}");
    windows_icon(&root);
    println!("cargo:rerun-if-changed=assets/plazcode.ico");
    println!("cargo:rerun-if-changed=assets/plazcode.png");
    println!("cargo:rerun-if-env-changed=RC");
    let parent = root.parent().unwrap();
    let nested = parent.join("PlazCode-Extension");
    let extension = if nested.join("manifest.json").is_file() { nested } else { parent.to_owned() };
    println!("cargo:rustc-env=PLAZCODE_EXTENSION_ROOT={}", extension.display());
    println!("cargo:rerun-if-changed=build.rs");
    for name in ["i18n-catalog.js", "i18n.js", "skills-ui.js", "workshop-ui.js", "byok-chat-ui.js", "toolkit-ui.js", "explorer-ui.js", "memory.js", "task-center.js", "templates.js", "version.js", "media.js", "theme-presets.js", "backdrop-fx.js", "headless-builder.js", "creator.js", "creator-ui.js", "creator-animations.luau"] {
        println!("cargo:rerun-if-changed={}", extension.join("core").join(name).display());
    }
    println!("cargo:rerun-if-changed={}", parent.join("PlazCode-Extension/manifest.json").display());
}
