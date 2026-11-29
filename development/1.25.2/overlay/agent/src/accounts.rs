//! Native account sessions. Passwords are sent only to the fixed HTTPS account
//! service and are never persisted. Remembered tokens stay in an AEAD-encrypted
//! device registry; the browser receives only public profile summaries.
use std::{collections::BTreeMap,path::{Path,PathBuf},sync::{atomic::{AtomicBool,Ordering},RwLock},time::Duration};
use anyhow::{Context,Result};
use base64::{Engine,engine::general_purpose::STANDARD};
use ring::aead;
use serde::{Deserialize,Serialize};
use serde_json::{json,Value};
use tokio::sync::Mutex;

pub const SERVICE:&str="https://plazcode-accounts.plazcode-stoveez.workers.dev";
/// The account service used up to 1.24.36. Profiles made there are moved to `SERVICE` the first time their owner signs in.
pub const LEGACY_SERVICE:&str="https://plazcode-accounts-stoveez.mistysong24.chatgpt.site";
pub static ACCESS:once_cell::sync::Lazy<tokio::sync::RwLock<()>>=once_cell::sync::Lazy::new(||tokio::sync::RwLock::new(()));
const AAD:&[u8]=b"PlazCode remembered profiles v1";
const MAX_REGISTRY:u64=1024*1024;
// Reserved local identity; the server creates UUIDv4 accounts, never this ID.
pub const GUEST_ID:&str="00000000-0000-0000-0000-000000000001";
#[derive(Clone,Serialize,Deserialize)]
pub struct DeviceBan {pub account_id:String,#[serde(default)]pub username:String,#[serde(default)]pub reason:String,#[serde(default)]pub terminated:bool,#[serde(default)]pub updated_at:u64}
#[derive(Clone,Serialize,Deserialize)]
struct Saved {id:String,username:String,#[serde(default)]user_id:String,token:Option<String>,expires_at:u64,#[serde(default)]appearance:Value,#[serde(default)]ui_migrated:bool}
#[derive(Default,Serialize,Deserialize)]
struct Registry {#[serde(default)]profiles:BTreeMap<String,Saved>,#[serde(default)]first_profile:Option<String>,#[serde(default)]device_ban:Option<DeviceBan>,#[serde(default)]reset_requests:Vec<ResetTicket>}
/// A password reset request sent from this computer. The secret proves to the
/// account service that this computer asked; it never leaves the encrypted registry
/// except to the service, and is never shown in the UI.
#[derive(Clone,Serialize,Deserialize)]
struct ResetTicket {id:String,secret:String,username:String,#[serde(default)]status:String,#[serde(default)]created_at:u64,#[serde(default)]expires_at:u64,#[serde(default)]deny_reason:String}
impl ResetTicket {
 fn open(&self)->bool{matches!(self.status.as_str(),"pending"|"approved")}
 fn view(&self)->Value{json!({"id":self.id,"username":self.username,"status":self.status,"created_at":self.created_at,"expires_at":self.expires_at,"deny_reason":self.deny_reason})}
 fn update(&mut self,v:&Value){if let Some(x)=v["status"].as_str(){self.status=x.into();}if let Some(x)=v["created_at"].as_u64(){self.created_at=x;}if let Some(x)=v["expires_at"].as_u64(){self.expires_at=x;}if let Some(x)=v["deny_reason"].as_str(){self.deny_reason=x.chars().take(200).collect();}}
}
#[derive(Serialize,Deserialize)]
struct Envelope {version:u32,nonce:String,ciphertext:String}
#[derive(Clone,Serialize)]
pub struct Active {pub id:String,pub username:String,pub user_id:String,pub epoch:String,pub offline:bool,pub guest:bool,pub migrate_ui:bool,pub owns_legacy_data:bool,pub is_owner:bool}
pub struct Candidate {saved:Saved,pub offline:bool,pub is_owner:bool}
#[derive(Debug)]
pub struct AccountError {pub status:u16,pub code:&'static str,pub message:String}
impl std::fmt::Display for AccountError{fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{f.write_str(&self.message)}}
impl std::error::Error for AccountError{}
fn failure(status:u16,code:&'static str,message:&str)->anyhow::Error{AccountError{status,code,message:message.into()}.into()}
pub fn now()->u64{chrono::Utc::now().timestamp_millis().max(0) as u64}
fn random(size:usize)->Result<Vec<u8>>{let mut bytes=vec![0;size];getrandom::getrandom(&mut bytes).map_err(|e|anyhow::anyhow!("Could not prepare account security: {e}"))?;Ok(bytes)}
fn hex(bytes:&[u8])->String{bytes.iter().map(|b|format!("{b:02x}")).collect()}
fn unhex(text:&str)->Result<Vec<u8>>{anyhow::ensure!(text.len()%2==0&&text.bytes().all(|b|b.is_ascii_hexdigit()),"Invalid encrypted profile data");(0..text.len()).step_by(2).map(|i|u8::from_str_radix(&text[i..i+2],16).map_err(Into::into)).collect()}
fn private_dir(path:&Path)->Result<()>{if path.exists(){anyhow::ensure!(!std::fs::symlink_metadata(path)?.file_type().is_symlink(),"Account directory must not be a symlink");}if path.exists(){anyhow::ensure!(!std::fs::symlink_metadata(path)?.file_type().is_symlink(),"Profile directory must not be a symlink");}std::fs::create_dir_all(path)?;#[cfg(unix)]{use std::os::unix::fs::PermissionsExt;std::fs::set_permissions(path,std::fs::Permissions::from_mode(0o700))?;}Ok(())}
fn write_private(path:&Path,bytes:&[u8])->Result<()>{use std::io::Write;let mut options=std::fs::OpenOptions::new();options.write(true).create_new(true);#[cfg(unix)]{use std::os::unix::fs::OpenOptionsExt;options.mode(0o600);}let mut file=options.open(path)?;file.write_all(bytes)?;file.sync_all()?;Ok(())}
fn device_key(root:&Path)->Result<[u8;32]>{private_dir(root)?;let path=root.join("accounts-local-key");if !path.exists(){let bytes=random(32)?;match write_private(&path,&bytes){Ok(())=>{},Err(e)if path.exists()=>{let _=e;},Err(e)=>return Err(e)}}anyhow::ensure!(!std::fs::symlink_metadata(&path)?.file_type().is_symlink(),"Saved account key must not be a symlink");let bytes=std::fs::read(path)?;bytes.try_into().map_err(|_|anyhow::anyhow!("Saved account key has the wrong size"))}
fn seal(registry:&Registry,key:&[u8;32])->Result<Vec<u8>>{let nonce:[u8;12]=random(12)?.try_into().unwrap();let mut bytes=serde_json::to_vec(registry)?;let key=aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_256_GCM,key).map_err(|_|anyhow::anyhow!("Account encryption unavailable"))?);key.seal_in_place_append_tag(aead::Nonce::assume_unique_for_key(nonce),aead::Aad::from(AAD),&mut bytes).map_err(|_|anyhow::anyhow!("Could not encrypt saved profiles"))?;Ok(serde_json::to_vec(&Envelope{version:1,nonce:hex(&nonce),ciphertext:STANDARD.encode(bytes)})?)}
fn open(bytes:&[u8],key:&[u8;32])->Result<Registry>{anyhow::ensure!(bytes.len() as u64<=MAX_REGISTRY,"Saved profile file is too large");let envelope:Envelope=serde_json::from_slice(bytes)?;anyhow::ensure!(envelope.version==1,"Unsupported saved profile format");let nonce:[u8;12]=unhex(&envelope.nonce)?.try_into().map_err(|_|anyhow::anyhow!("Invalid saved profile nonce"))?;let mut bytes=STANDARD.decode(envelope.ciphertext)?;let key=aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_256_GCM,key).map_err(|_|anyhow::anyhow!("Account decryption unavailable"))?);let clear=key.open_in_place(aead::Nonce::assume_unique_for_key(nonce),aead::Aad::from(AAD),&mut bytes).map_err(|_|anyhow::anyhow!("Saved sign-ins could not be unlocked"))?;let registry:Registry=serde_json::from_slice(clear)?;anyhow::ensure!(registry.profiles.len()<=50,"Too many saved profiles");for(id,p)in &registry.profiles{crate::profile_paths::profile_root(id)?;anyhow::ensure!(&p.id==id&&!p.username.is_empty()&&p.username.len()<=32,"Invalid saved profile");}Ok(registry)}
fn atomic_registry(path:&Path,registry:&Registry,key:&[u8;32])->Result<()>{let parent=path.parent().context("Missing profile registry directory")?;private_dir(parent)?;let temporary=parent.join(format!("accounts-{}.tmp",hex(&random(8)?)));let bytes=seal(registry,key)?;write_private(&temporary,&bytes)?;let backup=path.with_extension("backup");if path.exists(){anyhow::ensure!(!std::fs::symlink_metadata(path)?.file_type().is_symlink(),"Saved profiles must not be a symlink");if backup.exists(){std::fs::remove_file(&backup)?;}std::fs::rename(path,&backup)?;}if let Err(error)=std::fs::rename(&temporary,path){if backup.exists()&&!path.exists(){let _=std::fs::rename(&backup,path);}let _=std::fs::remove_file(&temporary);return Err(error.into());}Ok(())}
fn read_registry(path:&Path,key:&[u8;32])->Result<Registry>{let backup=path.with_extension("backup");let read=|file:&Path|->Result<Registry>{anyhow::ensure!(!std::fs::symlink_metadata(file)?.file_type().is_symlink(),"Saved profiles must not be a symlink");anyhow::ensure!(std::fs::metadata(file)?.len()<=MAX_REGISTRY,"Saved profile file is too large");open(&std::fs::read(file)?,key)};if path.exists(){match read(path){Ok(registry)=>return Ok(registry),Err(error)if !backup.exists()=>return Err(error),Err(_)=>{}}}if backup.exists(){return read(&backup);}Ok(Registry::default())}
fn appearance(path:&Path)->Value{std::fs::read(path.join("plazcode-settings.json")).ok().and_then(|bytes|serde_json::from_slice::<Value>(&bytes).ok()).and_then(|v|v.get("rsAppearance").cloned()).unwrap_or_else(||json!({"theme":"default","glow":"subtle","gradients":"on"}))}
fn copy_tree(source:&Path,target:&Path)->Result<()>{let metadata=std::fs::symlink_metadata(source)?;anyhow::ensure!(!metadata.file_type().is_symlink(),"Existing profile data contains a symbolic link; the original has been kept");if metadata.is_dir(){std::fs::create_dir_all(target)?;for entry in std::fs::read_dir(source)?{let entry=entry?;copy_tree(&entry.path(),&target.join(entry.file_name()))?;}}else if metadata.is_file(){std::fs::copy(source,target)?;}Ok(())}
fn migrate(root:&Path,first:bool)->Result<()>{migrate_from(root,first,&crate::profile_paths::legacy_data_root(),&crate::profile_paths::legacy_settings_path())}
fn migrate_from(root:&Path,first:bool,legacy:&Path,settings:&Path)->Result<()>{if root.exists(){anyhow::ensure!(!std::fs::symlink_metadata(root)?.file_type().is_symlink(),"Profile data must not be a symlink");}if root.join(".profile-ready").is_file(){return Ok(());}let parent=root.parent().context("Missing profile directory")?;private_dir(parent)?;if root.exists(){anyhow::ensure!(!std::fs::symlink_metadata(root)?.file_type().is_symlink(),"Profile data must not be a symlink");if !first {write_private(&root.join(".profile-ready"),b"1")?;return Ok(());}}
 let staging=parent.join(format!(".migrate-{}",hex(&random(8)?)));private_dir(&staging)?;
 let result=(||->Result<()>{if first{for name in ["memory.json","shared-learning.json","skills.json","skills.json.backup","vault-settings.json","checkpoints.json","chat-history.json","creations.json","toolkit","Vault","engram","templates"]{let source=legacy.join(name);if source.exists(){copy_tree(&source,&staging.join(name))?;}}if settings.is_file(){copy_tree(&settings,&staging.join("plazcode-settings.json"))?;}if let Some(folder)=settings.parent(){let config=folder.join("config.json");if config.is_file(){copy_tree(&config,&staging.join("config.json"))?;}}}write_private(&staging.join(".profile-ready"),b"1")?;if root.exists(){// Recovery may find data already created for this exact online identity. Never overwrite it.
 for entry in std::fs::read_dir(&staging)?{let entry=entry?;let target=root.join(entry.file_name());if !target.exists(){std::fs::rename(entry.path(),target)?;}}std::fs::remove_dir_all(&staging)?;
 }else{std::fs::rename(&staging,root)?;}Ok(())})();if result.is_err(){let _=std::fs::remove_dir_all(staging);}result}

pub struct Manager {
 root:PathBuf,file:PathBuf,key:[u8;32],registry:Mutex<Registry>,active:RwLock<Option<Active>>,required:AtomicBool,
 client:reqwest::Client,service:String,legacy_service:String,warning:RwLock<Option<String>>,
 #[cfg(debug_assertions)]service_access:Option<String>,
 /// Owners only: pending password reset requests from the last heartbeat.
 owner_resets:RwLock<Value>,
}
impl Manager {
 pub fn disabled()->Self{Self{root:PathBuf::new(),file:PathBuf::new(),key:[0;32],registry:Mutex::new(Registry::default()),active:RwLock::new(None),required:AtomicBool::new(false),client:reqwest::Client::new(),service:SERVICE.into(),legacy_service:LEGACY_SERVICE.into(),warning:RwLock::new(None),#[cfg(debug_assertions)]service_access:None,owner_resets:RwLock::new(Value::Null)}}
 pub fn load(headless:bool)->Result<Self>{let root=crate::profile_paths::legacy_data_root();let file=root.join("accounts.v1.json");let key=device_key(&root)?;let (mut registry,warning)=match read_registry(&file,&key){Ok(registry)=>(registry,None),Err(_)=>(Registry::default(),Some("Saved sign-ins could not be read. Use your username and password to recover access; your profile data has been kept.".into()))};let owner=root.join("first-profile");if owner.is_file(){let id=std::fs::read_to_string(&owner)?;crate::profile_paths::profile_root(id.trim())?;registry.first_profile=Some(id.trim().into());}
 if registry.first_profile.is_none()&&std::fs::read_dir(root.join("profiles")).ok().is_some_and(|entries|entries.flatten().any(|entry|entry.file_name().to_str().is_some_and(|id|id!=GUEST_ID&&crate::profile_paths::profile_root(id).is_ok()))){registry.first_profile=Some("00000000-0000-0000-0000-000000000000".into());}
 let required=!headless||root.join("profiles").join(GUEST_ID).exists()||registry.first_profile.is_some()||file.exists()||file.with_extension("backup").exists()||owner.exists();crate::profile_paths::initialize(required);
 #[allow(unused_mut)]let mut service=SERVICE.to_string();
 #[cfg(debug_assertions)]if let Ok(value)=std::env::var("PLAZCODE_ACCOUNT_SERVICE"){let url=reqwest::Url::parse(&value)?;anyhow::ensure!(url.scheme()=="http"&&url.host_str().and_then(|h|h.parse::<std::net::IpAddr>().ok()).is_some_and(|ip|ip.is_loopback()),"Debug account service must use a loopback address");service=value.trim_end_matches('/').into();}
 #[cfg(debug_assertions)]let require_profile=std::env::var("PLAZCODE_REQUIRE_PROFILE").ok().as_deref()==Some("1");
 #[cfg(not(debug_assertions))]let require_profile=false;
 let required=required||require_profile;if required{crate::profile_paths::initialize(true);}
 let builder=reqwest::Client::builder().connect_timeout(Duration::from_secs(4)).timeout(Duration::from_secs(15)).redirect(reqwest::redirect::Policy::none()).user_agent("PlazCode-accounts/1");
 #[cfg(debug_assertions)]let builder=if let Ok(path)=std::env::var("NODE_EXTRA_CA_CERTS"){builder.add_root_certificate(reqwest::Certificate::from_pem(&std::fs::read(path)?)?)}else{builder};
 Ok(Self{root,file,key,registry:Mutex::new(registry),active:RwLock::new(None),required:AtomicBool::new(required),client:builder.build()?,service,legacy_service:LEGACY_SERVICE.into(),warning:RwLock::new(warning),#[cfg(debug_assertions)]service_access:std::env::var("PLAZCODE_ACCOUNT_SERVICE_ACCESS").ok(),owner_resets:RwLock::new(Value::Null)})}
 pub fn begin_profile_mode(&self){self.required.store(true,Ordering::Release);}
 pub fn required(&self)->bool{self.required.load(Ordering::Acquire)}
 pub fn active(&self)->Option<Active>{self.active.read().unwrap_or_else(|e|e.into_inner()).clone()}
 pub async fn active_token(&self)->Option<String>{let active=self.active()?;if active.guest{return None;}self.registry.lock().await.profiles.get(&active.id).and_then(|p|p.token.clone())}
 pub fn lock(&self){*self.active.write().unwrap_or_else(|e|e.into_inner())=None;}
 pub fn warning(&self)->Option<String>{self.warning.read().unwrap_or_else(|e|e.into_inner()).clone()}
 pub fn set_warning(&self,message:Option<String>){*self.warning.write().unwrap_or_else(|e|e.into_inner())=message;}
 pub fn force_lock_with(&self,id:&str,username:&str,reason:&str,terminated:bool,lock_device:bool){
  let clean_reason=if reason.trim().is_empty(){"This account has been banned from PlazCode."}else{reason.trim()};
  if let Ok(mut registry)=self.registry.try_lock(){
   if let Some(saved)=registry.profiles.get_mut(id){
    saved.token=None;
   }
   if lock_device {
    registry.device_ban=Some(DeviceBan{account_id:id.to_string(),username:username.to_string(),reason:clean_reason.to_string(),terminated,updated_at:now()});
   }
   if !self.file.as_os_str().is_empty(){let _=atomic_registry(&self.file,&registry,&self.key);}
  }
  self.lock();
  self.set_warning(Some(clean_reason.to_string()));
 }
 pub async fn force_lock(&self,reason:&str){
  let active=self.active().filter(|a|!a.guest);
  let mut registry=self.registry.lock().await;
  if let Some(active)=active{
   if let Some(saved)=registry.profiles.get_mut(&active.id){
    saved.token=None;
   }
   registry.device_ban=Some(DeviceBan{account_id:active.id,username:active.username,reason:reason.to_string(),terminated:false,updated_at:now()});
   if !self.file.as_os_str().is_empty(){let _=atomic_registry(&self.file,&registry,&self.key);}
  }
  self.lock();
  self.set_warning(Some(reason.to_string()));
 }
 pub async fn record_device_ban(&self,account_id:&str,username:&str,reason:&str,terminated:bool){
  let mut registry=self.registry.lock().await;
  if let Some(saved)=registry.profiles.get_mut(account_id){saved.token=None;}
  registry.device_ban=Some(DeviceBan{account_id:account_id.to_string(),username:username.to_string(),reason:reason.to_string(),terminated,updated_at:now()});
  if !self.file.as_os_str().is_empty(){let _=atomic_registry(&self.file,&registry,&self.key);}
 }
 pub async fn clear_device_ban(&self){
  let mut registry=self.registry.lock().await;
  if registry.device_ban.is_some(){
   registry.device_ban=None;
   if !self.file.as_os_str().is_empty(){let _=atomic_registry(&self.file,&registry,&self.key);}
  }
 }
 fn device_hash(&self)->String{
  let mut ctx=ring::digest::Context::new(&ring::digest::SHA256);
  ctx.update(b"plazcode-device-v1:");
  ctx.update(&self.key);
  hex(ctx.finish().as_ref())
 }
 pub async fn heartbeat(&self,app_version:&str,closing:bool)->Result<bool>{
  let Some(active)=self.active()else{return Ok(false);};
  if active.guest{return Ok(true);}
  let Some(token)=self.registry.lock().await.profiles.get(&active.id).and_then(|p|p.token.clone())else{return Ok(true);};
  let body=json!({"status":if closing{"closing"}else{"active"},"app_version":app_version});
  match self.request_once_with(reqwest::Method::POST,"/v1/heartbeat",Some(body),Some(&token),None).await{
   Ok(value)=>{
    if let Some(current)=self.active.write().unwrap_or_else(|e|e.into_inner()).as_mut(){
     if let Some(owner)=value["is_owner"].as_bool(){current.is_owner=owner;}
     *self.owner_resets.write().unwrap_or_else(|e|e.into_inner())=if current.is_owner{value["reset_requests"].clone()}else{Value::Null};
     if let Some(uid)=value["user_id"].as_str().filter(|s|!s.is_empty()){current.user_id=uid.to_string();}
    }
    Ok(true)
   },
   Err(error)=>{
    if let Some(ae)=error.downcast_ref::<AccountError>(){
     if ae.code=="account_banned"||ae.code=="account_terminated"||(ae.status==401&&ae.code=="password_required"){
      if ae.code=="account_banned"||ae.code=="account_terminated"{
       self.record_device_ban(&active.id,&active.username,&ae.message,ae.code=="account_terminated").await;
       self.lock();
       self.set_warning(Some(ae.message.clone()));
      } else {
       self.force_lock_with(&active.id,&active.username,&ae.message,false,false);
      }
      return Ok(false);
     }
    }
    Ok(true)
   }
  }
 }
 pub async fn owner_request(&self,method:reqwest::Method,path:&str,body:Option<Value>,ram_owner_token:Option<&str>)->Result<Value>{
  let token=self.active_token().await;
  anyhow::ensure!(ram_owner_token.is_some()||token.is_some(),"Sign in as owner or enter an owner token first.");
  self.request_once_with(method,path,body,token.as_deref(),ram_owner_token).await
 }
 /// Pending password reset requests for owners (from the last heartbeat), for notifications.
 pub fn owner_reset_alert(&self)->Value{if !self.active().is_some_and(|a|a.is_owner){return Value::Null;}self.owner_resets.read().unwrap_or_else(|e|e.into_inner()).clone()}
 fn save_registry(&self,registry:&Registry)->Result<()>{if !self.file.as_os_str().is_empty(){atomic_registry(&self.file,registry,&self.key)?;}Ok(())}
 /// This computer's reset requests, without their secrets.
 pub async fn reset_requests(&self)->Value{Value::Array(self.registry.lock().await.reset_requests.iter().map(ResetTicket::view).collect())}
 /// Ask the owners to approve a password reset for `name`, from this computer.
 pub async fn request_reset(&self,name:&str,note:&str)->Result<Value>{
  anyhow::ensure!(name.len()>=3&&name.len()<=32&&name.as_bytes()[0].is_ascii_alphanumeric()&&name.bytes().all(|b|b.is_ascii_alphanumeric()||b"_.-".contains(&b)),"Enter the username of the profile you can't log in to");
  if let Some(open)=self.registry.lock().await.reset_requests.iter().find(|t|t.open()){return Err(failure(409,"reset_request_exists",&format!("You already have a password reset request for {}. Cancel it before sending a new one.",open.username)));}
  if let Some(ban)=self.registry.lock().await.device_ban.clone(){return Err(failure(403,if ban.terminated{"account_terminated"}else{"account_banned"},"Banned computers cannot request a password reset."));}
  let note:String=note.chars().filter(|c|!c.is_control()).take(200).collect();
  let mut last=None;
  for attempt in 0..5u64{
   if attempt>0{tokio::time::sleep(Duration::from_millis(1250*attempt)).await;}
   let proof=self.proof().await?;
   match self.request_once(reqwest::Method::POST,"/v1/password/reset-request",Some(json!({"username":name,"note":note,"proof":proof})),None).await{
    Ok(value)=>{
     let secret=value["secret"].as_str().filter(|s|s.len()==64&&s.bytes().all(|b|b.is_ascii_hexdigit())).context("The account service did not return a reset request")?.to_string();
     let id=value["request"]["id"].as_str().filter(|s|s.len()==32&&s.bytes().all(|b|b.is_ascii_hexdigit())).context("The account service did not return a reset request")?.to_string();
     let mut ticket=ResetTicket{id,secret,username:value["request"]["username"].as_str().unwrap_or(name).chars().take(32).collect(),status:"pending".into(),created_at:now(),expires_at:0,deny_reason:String::new()};ticket.update(&value["request"]);
     let view=ticket.view();
     let mut registry=self.registry.lock().await;registry.reset_requests.retain(|t|t.open());registry.reset_requests.push(ticket);self.save_registry(&registry)?;
     return Ok(view);
    }
    Err(error)=>{if error.downcast_ref::<AccountError>().is_some_and(|e|e.code=="busy"||e.code=="challenge_expired")&&attempt<4{last=Some(error);continue;}return Err(error);}
   }
  }
  Err(last.unwrap_or_else(||anyhow::anyhow!("Could not send the reset request")))
 }
 /// Ask the service where this computer's reset requests stand. Closed requests
 /// (denied, expired, cancelled, finished) are returned once and then forgotten.
 pub async fn refresh_reset_requests(&self)->Result<Value>{
  let tickets:Vec<ResetTicket>=self.registry.lock().await.reset_requests.clone();
  if tickets.is_empty(){return Ok(json!([]));}
  let body=json!({"requests":tickets.iter().map(|t|json!({"id":t.id,"secret":t.secret})).collect::<Vec<_>>()});
  let answer=match self.request_once(reqwest::Method::POST,"/v1/password/reset-status",Some(body),None).await{Ok(v)=>v,Err(_)=>return Ok(self.reset_requests().await)};
  let mut registry=self.registry.lock().await;
  for item in answer["requests"].as_array().cloned().unwrap_or_default(){
   if let Some(t)=registry.reset_requests.iter_mut().find(|t|Some(t.id.as_str())==item["id"].as_str()){if item["status"]=="unknown"{t.status="expired".into();}else{t.update(&item);}}
  }
  let views=Value::Array(registry.reset_requests.iter().map(ResetTicket::view).collect());
  registry.reset_requests.retain(|t|t.open());self.save_registry(&registry)?;
  Ok(views)
 }
 pub async fn cancel_reset(&self,id:&str)->Result<Value>{
  let ticket=self.registry.lock().await.reset_requests.iter().find(|t|t.id==id).cloned().context("That reset request is no longer on this computer")?;
  let result=self.request_once(reqwest::Method::POST,"/v1/password/reset-cancel",Some(json!({"id":ticket.id,"secret":ticket.secret})),None).await;
  if let Err(error)=&result{if !error.downcast_ref::<AccountError>().is_some_and(|e|e.status==404){return Err(result.err().unwrap());}}
  let mut registry=self.registry.lock().await;registry.reset_requests.retain(|t|t.id!=id);self.save_registry(&registry)?;
  Ok(json!({"ok":true}))
 }
 /// The owners approved: set the new password on this computer and sign in.
 pub async fn finish_reset(&self,id:&str,new_password:&str)->Result<Candidate>{
  anyhow::ensure!(new_password.chars().count()>=10&&new_password.len()<=512,"Use a new password of at least 10 characters");
  let ticket=self.registry.lock().await.reset_requests.iter().find(|t|t.id==id).cloned().context("That reset request is no longer on this computer")?;
  let mut outcome=None;
  for attempt in 0..5u64{
   if attempt>0{tokio::time::sleep(Duration::from_millis(1250*attempt)).await;}
   let proof=self.proof().await?;
   match self.request_once(reqwest::Method::POST,"/v1/password/reset-finish",Some(json!({"id":ticket.id,"secret":ticket.secret,"new_password":new_password,"proof":proof})),None).await{
    Ok(value)=>{outcome=Some(Ok(value));break;}
    Err(error)=>{if error.downcast_ref::<AccountError>().is_some_and(|e|e.code=="busy"||e.code=="challenge_expired")&&attempt<4{continue;}outcome=Some(Err(error));break;}
   }
  }
  let value=match outcome.context("Could not finish the password reset")?{
   Ok(value)=>value,
   Err(error)=>{if error.downcast_ref::<AccountError>().is_some_and(|e|e.status==410||e.status==404){let mut registry=self.registry.lock().await;registry.reset_requests.retain(|t|t.id!=id);self.save_registry(&registry)?;}return Err(error);}
  };
  let candidate=self.candidate_from(&value,None).await?;
  let mut registry=self.registry.lock().await;registry.reset_requests.retain(|t|t.id!=id);self.save_registry(&registry)?;
  Ok(candidate)
 }
 pub async fn has_saved(&self,id:&str)->bool{if id==GUEST_ID{return self.root.join("profiles").join(GUEST_ID).join(".profile-ready").is_file();}self.registry.lock().await.profiles.contains_key(id)}
 pub async fn portal(&self)->Value{let registry=self.registry.lock().await;let profiles=registry.profiles.values().map(|p|json!({"id":p.id,"username":p.username,"user_id":p.user_id,"picture_revision":crate::profile_picture::revision(&p.id),"appearance":crate::profile_paths::profile_root(&p.id).ok().filter(|root|root.join("plazcode-settings.json").is_file()).map(|root|appearance(&root)).unwrap_or_else(||p.appearance.clone()),"remembered":p.token.is_some()&&p.expires_at>now()})).collect::<Vec<_>>();json!({"enabled":self.required(),"profiles":profiles,"active":self.active(),"warning":self.warning.read().unwrap_or_else(|e|e.into_inner()).clone(),"device_ban":registry.device_ban,"reset_requests":registry.reset_requests.iter().map(ResetTicket::view).collect::<Vec<_>>()})}
 pub async fn check_ban_status(&self)->Result<Value>{
  let ban=self.registry.lock().await.device_ban.clone();
  let path=match &ban{
   Some(b) if !b.account_id.is_empty()=>format!("/v1/ban-status?account_id={}",b.account_id),
   _=>"/v1/ban-status".to_string(),
  };
  let value=self.request_once_with(reqwest::Method::GET,&path,None,None,None).await?;
  let terminated=value["terminated"].as_bool()==Some(true);
  let banned=value["banned"].as_bool()==Some(true)||terminated;
  let fallback_reason=ban.as_ref().map(|b|b.reason.as_str()).unwrap_or("");
  let reason=value["reason"].as_str().unwrap_or(fallback_reason).to_string();
  if !banned {
   if ban.is_some(){
    self.clear_device_ban().await;
    self.set_warning(None);
   }
   return Ok(json!({"ok":true,"banned":false,"terminated":false,"device_ban":Value::Null}));
  }
  let acct_id=ban.as_ref().map(|b|b.account_id.as_str()).filter(|s|!s.is_empty()).or_else(||value["account_id"].as_str()).unwrap_or("");
  let uname=ban.as_ref().map(|b|b.username.as_str()).filter(|s|!s.is_empty()).or_else(||value["username"].as_str()).unwrap_or("");
  self.record_device_ban(acct_id,uname,&reason,terminated).await;
  self.set_warning(Some(reason.clone()));
  let updated=self.registry.lock().await.device_ban.clone();
  Ok(json!({"ok":true,"banned":true,"terminated":terminated,"reason":reason,"device_ban":updated}))
 }
 // Only read-only requests and disposable challenges may replay automatically.
 // A lost registration response can hide a committed account; never reuse its proof.
 async fn request(&self,method:reqwest::Method,path:&str,body:Option<Value>,token:Option<&str>)->Result<Value>{
  let replay_safe=method==reqwest::Method::GET||path=="/v1/challenge";
  let result=self.request_once(method.clone(),path,body.clone(),token).await;
  if replay_safe&&result.as_ref().err().is_some_and(transient){
   tokio::time::sleep(Duration::from_millis(1250)).await;
   return self.request_once(method,path,body,token).await;
  }
  result
 }
 async fn request_once(&self,method:reqwest::Method,path:&str,body:Option<Value>,token:Option<&str>)->Result<Value>{
  self.request_once_with(method,path,body,token,None).await
 }
 async fn request_once_with(&self,method:reqwest::Method,path:&str,body:Option<Value>,token:Option<&str>,owner_token:Option<&str>)->Result<Value>{
  let base=self.service.clone();
  self.request_at(&base,method,path,body,token,owner_token).await
 }
 /// One request to `base` (the account service, or the old one while moving a profile over).
 async fn request_at(&self,base:&str,method:reqwest::Method,path:&str,body:Option<Value>,token:Option<&str>,owner_token:Option<&str>)->Result<Value>{
  let mut request=self.client.request(method,format!("{base}{path}"));
  if !self.root.as_os_str().is_empty()||self.key!=[0u8;32]{request=request.header("X-PlazCode-Device",self.device_hash());}
  if let Some(body)=body{request=request.json(&body);}if let Some(token)=token{request=request.bearer_auth(token);}if let Some(owner)=owner_token{request=request.header("X-Owner-Token",owner);}
  #[cfg(debug_assertions)]if base==SERVICE{if let Some(token)=&self.service_access{request=request.header("OAI-Sites-Authorization",format!("Bearer {token}"));}}
  let response=request.send().await.map_err(|_|failure(503,"offline","Could not reach the account service. Check your connection or use PlazCode as a guest."))?;
  let status=response.status();let kind=response.headers().get("content-type").and_then(|v|v.to_str().ok()).unwrap_or("").chars().take(60).collect::<String>();
  let mut stream=response.bytes_stream();let mut bytes=Vec::new();use futures::StreamExt;
  while let Some(chunk)=stream.next().await{let chunk=chunk.map_err(|_|failure(503,"offline","The account connection was interrupted. Please try again or use PlazCode as a guest."))?;anyhow::ensure!(bytes.len()+chunk.len()<=2*1024*1024,"Account response is too large");bytes.extend_from_slice(&chunk);}
  let value:Value=match serde_json::from_slice::<Value>(&bytes){Ok(value) if value.is_object()=>value,_=>{
   crate::events::record("app","warn","account.service","Account host returned an unreadable response",json!({"path":path,"status":status.as_u16(),"content_type":kind,"bytes":bytes.len()}));
   if status.is_client_error(){return Err(AccountError{status:status.as_u16(),code:if status.as_u16()==429{"rate_limited"}else{"service_access"},message:format!("The account host refused this request (HTTP {}). Please wait before trying again, or use PlazCode as a guest.",status.as_u16())}.into());}
   return Err(AccountError{status:503,code:"unexpected_answer",message:format!("The account service returned an unreadable answer (HTTP {}). Please try again or use PlazCode as a guest.",status.as_u16())}.into());
  }};
  if !status.is_success(){
   crate::events::record("app","warn","account.service","Account request did not finish",json!({"path":path,"status":status.as_u16()}));
   let message=value["error"].as_str().unwrap_or("The account service could not finish this request.").chars().take(240).collect::<String>();
   let code=if status.as_u16()==403&&(value["terminated"].as_bool()==Some(true)||value["code"].as_str()==Some("account_terminated")){"account_terminated"}else if status.as_u16()==403&&(value["code"].as_str()==Some("account_banned")||value["banned"].as_bool()==Some(true)){"account_banned"}else if status.as_u16()==429{if message.starts_with("Sign-in is busy."){"busy"}else{"rate_limited"}}else if status.is_server_error(){"offline"}else if value["code"].as_str()==Some("password_change_required"){"password_change_required"}else if value["code"].as_str()==Some("reset_request_exists"){"reset_request_exists"}else if value["code"].as_str()==Some("reset_request_closed"){"reset_request_closed"}else if value["code"].as_str()==Some("temporary_password_expired"){"temporary_password_expired"}else if status.as_u16()==401&&message.contains("challenge"){"challenge_expired"}else if status.as_u16()==401{"password_required"}else{"service_error"};
   return Err(AccountError{status:status.as_u16(),code,message}.into());
  }
  Ok(value)
 }
 async fn password_request(&self,name:&str,password:&str,create:bool,new_password:Option<&str>)->Result<Value>{
  // new_password: finish an owner-issued temporary password by choosing a new one.
  let path=if new_password.is_some(){"/v1/password/complete-reset"}else if create{"/v1/register"}else{"/v1/login"};
  // "Sign-in is busy" means the service is hashing other sign-ins; wait longer
  // for it (about 12 seconds in all) than for other temporary failures.
  for attempt in 0..5u64 {
   if attempt>0{tokio::time::sleep(Duration::from_millis(1250*attempt)).await;}
   let result=self.credentials_once(path,name,password,new_password).await;
   match result{
    Ok(value)=>return Ok(value),
    Err(error)=>{
     let account=error.downcast_ref::<AccountError>();
     let busy=account.is_some_and(|e|e.code=="busy"||e.code=="challenge_expired");
     if busy&&attempt<4{continue;}
     if create&&!busy&&(transient(&error)||account.is_some_and(|e|e.status==409)){
      // Recover an account whose successful response was lost. A conflict alone
      // never grants access: the same password must authenticate a fresh login.
      match self.credentials_once("/v1/login",name,password,None).await{
       Ok(value)=>return Ok(value),
       Err(login_error)=>{
        let rejected=login_error.downcast_ref::<AccountError>().is_some_and(|e|e.code=="password_required");
        if rejected&&transient(&error)&&attempt<2{continue;}
        if !rejected{return Err(login_error);}
       }
      }
     }else if transient(&error)&&!create&&attempt<2{continue;}
     return Err(error);
    }
   }
  }
  unreachable!()
 }
 async fn credentials_once(&self,path:&str,name:&str,password:&str,new_password:Option<&str>)->Result<Value>{
  let proof=self.proof().await?;
  let mut body=json!({"username":name,"password":password,"proof":proof});
  if let Some(new_password)=new_password{body["new_password"]=json!(new_password);}
  self.request(reqwest::Method::POST,path,Some(body),None).await
 }
 async fn proof(&self)->Result<Value>{let base=self.service.clone();self.proof_at(&base).await}
 async fn proof_at(&self,base:&str)->Result<Value>{let challenge=self.request_at(base,reqwest::Method::POST,"/v1/challenge",Some(json!({})),None,None).await?;let id=challenge["id"].as_str().unwrap_or("").to_string();let bits=challenge["bits"].as_u64().unwrap_or(0) as u32;anyhow::ensure!(id.len()==48&&id.bytes().all(|b|b.is_ascii_hexdigit())&&(1..=22).contains(&bits),"Invalid account challenge");let copy=id.clone();let nonce=tokio::task::spawn_blocking(move||solve(&copy,bits)).await??;Ok(json!({"id":id,"nonce":nonce}))}
 pub async fn authenticate(&self,id:Option<&str>,name:&str,password:&str,create:bool)->Result<Candidate>{self.authenticate_with(id,name,password,create,None).await}
 /// Sign in with an owner-issued temporary password and set `new_password` in the same step.
 pub async fn complete_password_reset(&self,id:Option<&str>,name:&str,temporary:&str,new_password:&str)->Result<Candidate>{
  anyhow::ensure!(new_password.chars().count()>=10&&new_password.len()<=512,"Use a new password of at least 10 characters");
  anyhow::ensure!(new_password!=temporary,"Choose a new password that is different from the temporary one");
  self.authenticate_with(id,name,temporary,false,Some(new_password)).await
 }
 async fn authenticate_with(&self,id:Option<&str>,name:&str,password:&str,create:bool,new_password:Option<&str>)->Result<Candidate>{
  let existing_ban=self.registry.lock().await.device_ban.clone();
  if let Some(ban)=&existing_ban{
   if create{
    let code=if ban.terminated{"account_terminated"}else{"account_banned"};
    return Err(failure(403,code,&format!("You are currently {} from PlazCode and cannot create new profiles. ({})",if ban.terminated{"permanently terminated"}else{"banned"},ban.reason)));
   }
   if ban.terminated{
    return Err(failure(403,"account_terminated",&format!("Your account was permanently terminated and cannot sign in to PlazCode. ({})",ban.reason)));
   }
   let same_target=id.is_some_and(|i|i==ban.account_id)||(!name.is_empty()&&!ban.username.is_empty()&&name.eq_ignore_ascii_case(&ban.username));
   if !same_target{
    return Err(failure(403,"account_banned",&format!("Your profile ({}) is banned from PlazCode, so you cannot sign in to other profiles.",ban.username)));
   }
  }
  if password.is_empty()&&!create{let id=id.context("Choose a profile")?;let cached=self.registry.lock().await.profiles.get(id).cloned().context("Choose a saved profile")?;let token=cached.token.as_deref().ok_or_else(||failure(401,"password_required","Enter your password to log in."))?;if cached.expires_at<=now(){return Err(failure(401,"password_required","Enter your password to log in again."));}match self.request(reqwest::Method::GET,"/v1/session",None,Some(token)).await{Ok(value)=>{anyhow::ensure!(value["profile"]["id"]==cached.id,"Account identity changed");let mut saved=cached;if let Some(uid)=value["profile"]["user_id"].as_str().filter(|s|!s.is_empty()){saved.user_id=uid.to_string();}saved.expires_at=value["expires_at"].as_u64().unwrap_or(saved.expires_at);let is_owner=value["profile"]["is_owner"].as_bool().unwrap_or(false);self.clear_device_ban().await;return Ok(Candidate{saved,offline:false,is_owner});},Err(error)=>{if error.downcast_ref::<AccountError>().is_some_and(|e|e.status>=500||e.status==429){if self.registry.lock().await.device_ban.is_some(){return Err(failure(403,"account_banned","This profile is banned from PlazCode.")); }return Ok(Candidate{saved:cached,offline:true,is_owner:false});}if let Some(ae)=error.downcast_ref::<AccountError>(){if ae.code=="password_required"||ae.code=="account_banned"||ae.code=="account_terminated"{let mut registry=self.registry.lock().await;if let Some(saved)=registry.profiles.get_mut(id){saved.token=None;}if ae.code=="account_banned"||ae.code=="account_terminated"{registry.device_ban=Some(DeviceBan{account_id:cached.id.clone(),username:cached.username.clone(),reason:ae.message.clone(),terminated:ae.code=="account_terminated",updated_at:now()});}if !self.file.as_os_str().is_empty(){atomic_registry(&self.file,&registry,&self.key)?;}}}return Err(error);}}}
  anyhow::ensure!(name.len()>=3&&name.len()<=32&&name.as_bytes()[0].is_ascii_alphanumeric()&&name.bytes().all(|b|b.is_ascii_alphanumeric()||b"_.-".contains(&b)),"Use 3–32 letters, numbers, dots, underscores or hyphens for your username");
  if create { validate_registration_username(name)?; }
  anyhow::ensure!(password.chars().count()>=10&&password.len()<=512,"Use a password of at least 10 characters");
  let value=match self.password_request(name,password,create,new_password).await{
   Ok(v)=>v,
   Err(error)=>{
    self.note_ban(id,name,&error).await;
    // A profile made before the account service moved is not on the new one yet. If the
    // same name and password work on the old service, move the profile over now.
    let rejected=!create&&new_password.is_none()&&error.downcast_ref::<AccountError>().is_some_and(|e|e.code=="password_required");
    if !rejected{return Err(error);}
    match self.migrate_legacy(name,password).await{
     Ok(Some(v))=>v,
     Ok(None)=>return Err(error),
     Err(moved)=>{self.note_ban(id,name,&moved).await;return Err(moved);}
    }
   }
  };
  self.candidate_from(&value,id).await
 }
 async fn note_ban(&self,id:Option<&str>,name:&str,error:&anyhow::Error){
  if let Some(ae)=error.downcast_ref::<AccountError>(){
   if ae.code=="account_banned"||ae.code=="account_terminated"{
    self.record_device_ban(id.unwrap_or(""),name,&ae.message,ae.code=="account_terminated").await;
   }
  }
 }
 /// Sign in to the old account service with the same name and password, then ask the new one
 /// to move that profile over (same profile ID, User ID, password and synced settings).
 /// `Ok(None)` means there is no such old profile, or the old service cannot be reached.
 async fn migrate_legacy(&self,name:&str,password:&str)->Result<Option<Value>>{
  let legacy=self.legacy_service.clone();
  if legacy.is_empty()||legacy==self.service{return Ok(None);}
  let old=match self.legacy_login(&legacy,name,password).await{
   Ok(value)=>value,
   Err(error)=>{
    if error.downcast_ref::<AccountError>().is_some_and(|e|e.code=="account_banned"||e.code=="account_terminated"){return Err(error);}
    return Ok(None);
   }
  };
  let Some(token)=old["token"].as_str().filter(|s|s.len()==64&&s.bytes().all(|b|b.is_ascii_hexdigit())).map(str::to_string) else{return Ok(None);};
  for attempt in 0..5u64{
   if attempt>0{tokio::time::sleep(Duration::from_millis(1250*attempt)).await;}
   let proof=self.proof().await?;
   let body=json!({"username":name,"password":password,"legacy_token":token,"proof":proof});
   match self.request(reqwest::Method::POST,"/v1/migrate-legacy",Some(body),None).await{
    Ok(value)=>{crate::events::record("app","info","account.moved","Moved a profile from the old account service",json!({}));return Ok(Some(value));}
    Err(error)=>{
     let busy=error.downcast_ref::<AccountError>().is_some_and(|e|e.code=="busy"||e.code=="challenge_expired");
     if busy&&attempt<4{continue;}
     return Err(error);
    }
   }
  }
  unreachable!()
 }
 async fn legacy_login(&self,base:&str,name:&str,password:&str)->Result<Value>{
  for attempt in 0..3u64{
   if attempt>0{tokio::time::sleep(Duration::from_millis(1250*attempt)).await;}
   let proof=self.proof_at(base).await?;
   let body=json!({"username":name,"password":password,"proof":proof});
   match self.request_at(base,reqwest::Method::POST,"/v1/login",Some(body),None,None).await{
    Ok(value)=>return Ok(value),
    Err(error)=>{
     let retry=error.downcast_ref::<AccountError>().is_some_and(|e|e.code=="busy"||e.code=="challenge_expired");
     if retry&&attempt<2{continue;}
     return Err(error);
    }
   }
  }
  unreachable!()
 }
 async fn candidate_from(&self,value:&Value,id:Option<&str>)->Result<Candidate>{
  let profile=&value["profile"];let remote_id=profile["id"].as_str().context("Account identity is missing")?.to_string();crate::profile_paths::profile_root(&remote_id)?;anyhow::ensure!(remote_id!=GUEST_ID,"Invalid online account identity");if let Some(id)=id{anyhow::ensure!(id==remote_id,"The selected profile does not match this account");}let token=value["token"].as_str().filter(|s|s.len()==64&&s.bytes().all(|b|b.is_ascii_hexdigit())).context("Invalid account session")?.to_string();let username=profile["username"].as_str().filter(|s|!s.is_empty()&&s.len()<=32).context("Invalid account username")?.to_string();let user_id=profile["user_id"].as_str().unwrap_or("").to_string();let is_owner=profile["is_owner"].as_bool().unwrap_or(false);self.clear_device_ban().await;Ok(Candidate{saved:Saved{id:remote_id,username,user_id,token:Some(token),expires_at:value["expires_at"].as_u64().context("Invalid session expiry")?,appearance:Value::Null,ui_migrated:false},offline:false,is_owner})
 }
 pub async fn commit(&self,candidate:Candidate)->Result<Active>{self.required.store(true,Ordering::Release);let mut registry=self.registry.lock().await;registry.device_ban=None;let mut saved=candidate.saved;if let Some(previous)=registry.profiles.get(&saved.id){saved.appearance=previous.appearance.clone();saved.ui_migrated=previous.ui_migrated;if saved.user_id.is_empty(){saved.user_id=previous.user_id.clone();}}anyhow::ensure!(registry.profiles.contains_key(&saved.id)||registry.profiles.len()<50,"This computer already has 50 saved profiles. Remove a saved sign-in first.");if registry.first_profile.is_none(){let owner=self.root.join("first-profile");if owner.exists(){registry.first_profile=Some(std::fs::read_to_string(&owner)?.trim().into());}else{write_private(&owner,saved.id.as_bytes())?;registry.first_profile=Some(saved.id.clone());}}
 registry.profiles.insert(saved.id.clone(),saved.clone());atomic_registry(&self.file,&registry,&self.key)?;let first=registry.first_profile.as_deref()==Some(saved.id.as_str());drop(registry);let root=crate::profile_paths::profile_root(&saved.id)?;let destination=root.clone();tokio::task::spawn_blocking(move||migrate(&destination,first)).await??;saved.appearance=appearance(&root);let active=Active{id:saved.id.clone(),username:saved.username.clone(),user_id:saved.user_id.clone(),epoch:hex(&random(16)?),offline:candidate.offline,guest:false,migrate_ui:first&&!saved.ui_migrated,owns_legacy_data:first,is_owner:candidate.is_owner};let mut registry=self.registry.lock().await;registry.profiles.insert(saved.id.clone(),saved);atomic_registry(&self.file,&registry,&self.key)?;*self.active.write().unwrap_or_else(|e|e.into_inner())=Some(active.clone());*self.warning.write().unwrap_or_else(|e|e.into_inner())=None;Ok(active)}
 pub async fn enter_guest(&self)->Result<Active>{
  if !cfg!(test)||self.service!=SERVICE {
   let _=self.check_ban_status().await;
  }
  if let Some(ban)=self.registry.lock().await.device_ban.clone(){
   let code=if ban.terminated{"account_terminated"}else{"account_banned"};
   return Err(failure(403,code,&format!("Banned accounts cannot use Guest mode on PlazCode. ({})",ban.reason)));
  }
  self.begin_profile_mode();
  let root=self.root.join("profiles").join(GUEST_ID);let destination=root.clone();
  tokio::task::spawn_blocking(move||migrate(&destination,false)).await??;
  let active=Active{id:GUEST_ID.into(),username:"Guest".into(),user_id:String::new(),epoch:hex(&random(16)?),offline:false,guest:true,migrate_ui:false,owns_legacy_data:false,is_owner:false};
  *self.active.write().unwrap_or_else(|e|e.into_inner())=Some(active.clone());
  Ok(active)
 }
 pub async fn acknowledge_ui(&self)->Result<()>{let active=self.active().context("Sign in first")?;if active.guest{return Ok(());}let mut registry=self.registry.lock().await;if let Some(saved)=registry.profiles.get_mut(&active.id){saved.ui_migrated=true;}atomic_registry(&self.file,&registry,&self.key)?;if let Some(active)=self.active.write().unwrap_or_else(|e|e.into_inner()).as_mut(){active.migrate_ui=false;}Ok(())}
 pub async fn cache_appearance(&self,value:Value)->Result<()>{if let Some(active)=self.active(){if active.guest{return Ok(());}let mut registry=self.registry.lock().await;if let Some(saved)=registry.profiles.get_mut(&active.id){saved.appearance=value;}atomic_registry(&self.file,&registry,&self.key)?;}Ok(())}
 pub async fn remove(&self,id:&str)->Result<()>{anyhow::ensure!(self.active().is_none(),"Sign out before removing a saved profile");let saved={let mut registry=self.registry.lock().await;let saved=registry.profiles.remove(id).context("Choose a saved profile")?;atomic_registry(&self.file,&registry,&self.key)?;atomic_registry(&self.file,&registry,&self.key)?;saved};if let Some(token)=saved.token{let _=self.request(reqwest::Method::DELETE,"/v1/session",None,Some(&token)).await;}Ok(())}
 pub async fn cloud_read(&self)->Result<Value>{let active=self.active().context("Sign in first")?;anyhow::ensure!(!active.guest,"Guest data stays on this computer and cannot sync");let token=self.registry.lock().await.profiles.get(&active.id).and_then(|p|p.token.clone()).context("Sign in again to sync")?;self.request(reqwest::Method::GET,"/v1/sync",None,Some(&token)).await}
 pub async fn cloud_write(&self,revision:u64,document:Value)->Result<Value>{let active=self.active().context("Sign in first")?;anyhow::ensure!(!active.guest,"Guest data stays on this computer and cannot sync");let token=self.registry.lock().await.profiles.get(&active.id).and_then(|p|p.token.clone()).context("Sign in again to sync")?;self.request(reqwest::Method::PUT,"/v1/sync",Some(json!({"revision":revision,"document":document})),Some(&token)).await}
}
const SEVERE_SUBSTRINGS:&[&str]=&[
 "nigger","nigga","faggot","fagget","tranny","retard",
 "wetback","raghead","towelhead","cameljockey",
 "porn","porno","hentai","blowjob","handjob","rimjob","footjob","boobjob","deepthroat","gangbang","bukkake","creampie","cunnilingus","fellatio","masturbat","jackoff","jerkoff",
 "dildo","fleshlight","orgasm","onlyfans","rule34",
 "pussy","vagina","clitoris","penis","scrotum","testicle","boobies","titties","whore","slut",
 "pedophil","paedophil","childporn","csam","lolicon","shotacon","bestiality","zoophil","incest","necrophil",
 "nazi","hitler","swastika","whitepower",
];
const SEVERE_WHOLE_TOKENS:&[&str]=&[
 "fag","fags","niga","nig","kike","chink","spic","gook","coon","dyke","paki","beaner","honky",
 "sex","sexy","cum","cums","jizz","splooge","anal","anus","tit","tits","boob","boobs","clit",
 "cock","cocks","dick","dicks","wang","dong","boner","fap","fapping","milf","dilf","bdsm","fetish","kink","kinky","erotic","nsfw","vibrator",
 "rape","raped","raping","rapist","pedo","loli","shota","kkk","isis","kys","suicide","selfharm","thot","skank","holocaust","genocide","lynch","r34",
];
const SAFE_PREFIX_EXEMPT:&[&str]=&[
 "analysis","analytics","analytic","analog","analogue","titan","titanium","title","titled","peacock","cockpit","cocktail",
 "scunthorpe","classic","classes","document","documents","grape","drape","scrape","therapist","therapy","tycoon","spicy",
 "cumulus","accumulate","cucumber","circuit","circumstance","essex","sussex","middlesex","sextant","sexton",
 "lollipop","dickens","dictate","dickinson","hancock","babcock","woodcock",
];
fn normalize_name_for_filter(raw:&str)->String{
 let mut out=String::with_capacity(raw.len());
 let mut prev='\0';
 let mut run=0u8;
 for ch in raw.chars(){
  let mapped=match ch.to_ascii_lowercase(){
   '0'=>'o','1'=>'i','3'=>'e','4'=>'a','5'=>'s','7'=>'t','@'=>'a','$'=>'s','!'=>'i',
   other=>other,
  };
  if mapped.is_ascii_alphabetic(){
   if mapped==prev{run=run.saturating_add(1);if run>=3{continue;}}else{prev=mapped;run=1;}
   out.push(mapped);
  }
 }
 out
}
fn split_username_segments(raw:&str)->Vec<String>{
 let mut camel=String::with_capacity(raw.len()+8);
 let chars:Vec<char>=raw.chars().collect();
 for(i,&c)in chars.iter().enumerate(){
  if i>0 && c.is_ascii_uppercase() && chars[i-1].is_ascii_lowercase(){camel.push(' ');}
  camel.push(c);
 }
 camel.split(|c:char|matches!(c,'.'|'_'|'-'|' ')|c.is_ascii_digit()).map(|s|s.trim().to_ascii_lowercase()).filter(|s|!s.is_empty()).collect()
}
pub fn is_appropriate_username(name:&str)->bool{
 let raw=name.trim();
 if raw.is_empty(){return true;}
 for tok in split_username_segments(raw){
  if SAFE_PREFIX_EXEMPT.contains(&tok.as_str()){continue;}
  let norm=normalize_name_for_filter(&tok);
  if SEVERE_WHOLE_TOKENS.contains(&tok.as_str())||SEVERE_WHOLE_TOKENS.contains(&norm.as_str()){return false;}
 }
 for raw_tok in raw.split(|c:char|matches!(c,'.'|'_'|'-')).map(|s|s.trim().to_ascii_lowercase()).filter(|s|!s.is_empty()){
  if SAFE_PREFIX_EXEMPT.contains(&raw_tok.as_str()){continue;}
  let norm=normalize_name_for_filter(&raw_tok);
  if SEVERE_WHOLE_TOKENS.contains(&raw_tok.as_str())||SEVERE_WHOLE_TOKENS.contains(&norm.as_str()){return false;}
 }
 let lower=raw.to_ascii_lowercase();
 let compact=normalize_name_for_filter(raw);
 for bad in SEVERE_SUBSTRINGS{
  if lower.contains(bad)||compact.contains(bad){return false;}
 }
 true
}
pub fn validate_registration_username(name:&str)->Result<()>{
 anyhow::ensure!(is_appropriate_username(name),"That profile name is not allowed. Choose a respectful name without slurs or explicit content.");
 Ok(())
}
fn transient(error:&anyhow::Error)->bool{error.downcast_ref::<AccountError>().is_some_and(|e|e.code=="busy"||e.status>=500)}
fn solve(id:&str,bits:u32)->Result<u32>{let prefix=format!("{id}:");let mut context=ring::digest::Context::new(&ring::digest::SHA256);context.update(prefix.as_bytes());let started=std::time::Instant::now();for nonce in 0..(1u32<<26){let mut digest=context.clone();digest.update(nonce.to_string().as_bytes());let digest=digest.finish();let full=(bits/8) as usize;let partial=bits%8;if digest.as_ref()[..full].iter().all(|b|*b==0)&&(partial==0||digest.as_ref()[full]>>(8-partial)==0){return Ok(nonce);}if nonce%4096==0&&started.elapsed()>Duration::from_secs(12){break;}}anyhow::bail!("Preparing secure sign-in took too long. Please try again.")}

#[cfg(test)]mod tests{
 use super::*;
 #[test]fn tokens_are_encrypted_authenticated_and_key_bound(){let registry=Registry{profiles:BTreeMap::from([("12345678-1234-1234-1234-123456789abc".into(),Saved{id:"12345678-1234-1234-1234-123456789abc".into(),username:"UniquePrivateProfileName".into(),user_id:"PC-2345-6789".into(),token:Some("a".repeat(64)),expires_at:1,appearance:Value::Null,ui_migrated:false})]),first_profile:None,device_ban:None,reset_requests:Vec::new()};let bytes=seal(&registry,&[7;32]).unwrap();let text=String::from_utf8(bytes.clone()).unwrap();assert!(!text.contains("UniquePrivateProfileName"));assert!(!text.contains(&"a".repeat(64)));assert_eq!(open(&bytes,&[7;32]).unwrap().profiles.len(),1);assert!(open(&bytes,&[8;32]).is_err());let mut modified:Value=serde_json::from_slice(&bytes).unwrap();modified["nonce"]=json!("0".repeat(24));assert!(open(&serde_json::to_vec(&modified).unwrap(),&[7;32]).is_err());}
 #[test]fn proof_uses_the_server_protocol(){let id="0".repeat(48);let nonce=solve(&id,8).unwrap();assert_eq!(ring::digest::digest(&ring::digest::SHA256,format!("{id}:{nonce}").as_bytes()).as_ref()[0],0);}
 #[test]fn registry_recovers_the_last_complete_backup(){let dir=std::env::temp_dir().join(format!("plazcode-profile-crypto-{}",hex(&random(6).unwrap())));private_dir(&dir).unwrap();let path=dir.join("accounts.v1.json");let registry=Registry::default();atomic_registry(&path,&registry,&[4;32]).unwrap();atomic_registry(&path,&registry,&[4;32]).unwrap();std::fs::write(&path,b"broken").unwrap();assert!(read_registry(&path,&[4;32]).is_ok());assert!(read_registry(&path,&[5;32]).is_err());std::fs::remove_dir_all(dir).unwrap();}
}

#[cfg(test)]mod migration_tests{use super::*;
 #[test]fn legacy_data_moves_only_to_first_identity_and_originals_survive(){let dir=std::env::temp_dir().join(format!("plazcode-migration-{}",hex(&random(8).unwrap())));let legacy=dir.join("legacy");private_dir(&legacy).unwrap();std::fs::write(legacy.join("memory.json"),b"private memory").unwrap();std::fs::write(legacy.join("not-profile-data"),b"secret device key").unwrap();let settings=dir.join("old-settings.json");std::fs::write(&settings,b"old settings").unwrap();let first=dir.join("profiles/first");migrate_from(&first,true,&legacy,&settings).unwrap();assert_eq!(std::fs::read(first.join("memory.json")).unwrap(),b"private memory");assert_eq!(std::fs::read(legacy.join("memory.json")).unwrap(),b"private memory");assert!(!first.join("not-profile-data").exists());std::fs::write(first.join("memory.json"),b"new profile edits").unwrap();migrate_from(&first,true,&legacy,&settings).unwrap();assert_eq!(std::fs::read(first.join("memory.json")).unwrap(),b"new profile edits");let second=dir.join("profiles/second");migrate_from(&second,false,&legacy,&settings).unwrap();assert!(!second.join("memory.json").exists());assert!(!second.join("plazcode-settings.json").exists());std::fs::remove_dir_all(dir).unwrap();}
 #[cfg(unix)]#[test]fn migration_rejects_symlinks_and_keeps_originals(){use std::os::unix::fs::symlink;let dir=std::env::temp_dir().join(format!("plazcode-migration-link-{}",hex(&random(8).unwrap())));private_dir(&dir).unwrap();let legacy=dir.join("legacy");private_dir(&legacy).unwrap();let original=dir.join("original");std::fs::write(&original,b"private").unwrap();symlink(&original,legacy.join("memory.json")).unwrap();assert!(migrate_from(&dir.join("profiles/new"),true,&legacy,&dir.join("none")).is_err());assert_eq!(std::fs::read(original).unwrap(),b"private");assert!(!dir.join("profiles/new/.profile-ready").exists());std::fs::remove_dir_all(dir).unwrap();}
}

/// Studio callbacks do not carry browser headers. Give every dispatched command
/// a profile-bound wire ID, then restore the caller ID only for the same session.
#[derive(Default)]pub struct ResultRoutes{next:std::sync::atomic::AtomicU64,entries:std::sync::Mutex<BTreeMap<String,(String,String)>>}
impl ResultRoutes{
 pub fn issue(&self,epoch:&str,id:&str)->String{let wire=format!("pc-{epoch}-{}",self.next.fetch_add(1,Ordering::Relaxed));let mut entries=self.entries.lock().unwrap_or_else(|e|e.into_inner());if entries.len()>=512{entries.clear();}entries.insert(wire.clone(),(epoch.into(),id.into()));wire}
 pub fn consume(&self,epoch:&str,wire:&str)->Option<String>{self.entries.lock().unwrap_or_else(|e|e.into_inner()).remove(wire).and_then(|(owner,id)|(owner==epoch).then_some(id))}
 pub fn clear(&self){self.entries.lock().unwrap_or_else(|e|e.into_inner()).clear();}
}
#[cfg(test)]mod result_route_tests{use super::*;#[test]fn late_studio_results_cannot_reach_a_new_profile_even_with_reused_caller_ids(){let routes=ResultRoutes::default();let old=routes.issue("old-session","p-1");routes.clear();let new=routes.issue("new-session","p-1");assert_ne!(old,new);assert_eq!(routes.consume("new-session",&old),None);assert_eq!(routes.consume("new-session",&new),Some("p-1".into()));assert_eq!(routes.consume("new-session",&new),None);}}

#[cfg(test)]mod ui_migration_tests{use super::*;#[tokio::test]async fn completed_ui_migration_does_not_restore_deleted_wallpaper_on_page_reload(){let dir=std::env::temp_dir().join(format!("plazcode-ui-migration-{}",hex(&random(8).unwrap())));private_dir(&dir).unwrap();let mut manager=Manager::disabled();manager.file=dir.join("accounts.v1.json");manager.root=dir.clone();manager.key=[1;32];*manager.active.write().unwrap()=Some(Active{id:"12345678-1234-1234-1234-123456789abc".into(),username:"Test".into(),user_id:"PC-2345-6789".into(),epoch:"test".into(),offline:false,guest:false,migrate_ui:true,owns_legacy_data:true,is_owner:false});manager.acknowledge_ui().await.unwrap();assert!(!manager.active().unwrap().migrate_ui);std::fs::remove_dir_all(dir).unwrap();}}

#[cfg(test)]mod recovery_tests{
 use super::*;
 use std::sync::Arc;
 #[derive(Default)]struct Script{mode:u8,challenges:u64,registers:u32,logins:u32,sessions:u32,proofs:std::collections::BTreeSet<String>}
 fn session()->Value{json!({"profile":{"id":"12345678-1234-4234-8234-123456789abc","username":"TestBuilder"},"token":"a".repeat(64),"expires_at":now()+86400000})}
 async fn mock(axum::extract::State(state):axum::extract::State<Arc<Mutex<Script>>>,uri:axum::http::Uri,axum::Json(body):axum::Json<Value>)->axum::response::Response{
  use axum::response::IntoResponse;
  let mut state=state.lock().await;
  if uri.path()=="/v1/challenge"{state.challenges+=1;let id=format!("{:048x}",state.challenges);state.proofs.insert(id.clone());return axum::Json(json!({"id":id,"bits":8})).into_response();}
  let id=body["proof"]["id"].as_str().unwrap();assert!(state.proofs.remove(id),"Each password attempt must consume a fresh proof");
  let digest=ring::digest::digest(&ring::digest::SHA256,format!("{}:{}",id,body["proof"]["nonce"]).as_bytes());assert_eq!(digest.as_ref()[0],0);
  if uri.path()=="/v1/register"{
   state.registers+=1;
   if state.mode==8&&state.registers<=3{return (axum::http::StatusCode::TOO_MANY_REQUESTS,axum::Json(json!({"error":"Sign-in is busy. Please try again in a moment."}))).into_response();}
   if state.mode==1&&state.registers==1{return (axum::http::StatusCode::TOO_MANY_REQUESTS,axum::Json(json!({"error":"Sign-in is busy. Please try again in a moment."}))).into_response();}
   if state.mode==4{return (axum::http::StatusCode::TOO_MANY_REQUESTS,axum::Json(json!({"error":"Too many attempts. Please try again later."}))).into_response();}
   if state.mode==5{return (axum::http::StatusCode::TOO_MANY_REQUESTS,axum::response::Html("Host rate limit")).into_response();}
   if state.mode==2{return (axum::http::StatusCode::BAD_GATEWAY,axum::response::Html("Temporary host error after account creation")).into_response();}
   if state.mode==3{return (axum::http::StatusCode::CONFLICT,axum::Json(json!({"error":"That username is already taken."}))).into_response();}
   return (axum::http::StatusCode::CREATED,axum::Json(session())).into_response();
  }
  if uri.path()=="/v1/password/complete-reset"{
   assert_eq!(state.mode,9);assert_eq!(body["password"],"TEMP-CODE-1234");assert_eq!(body["new_password"],"brand-new-password");state.registers+=100;
   return axum::Json(session()).into_response();
  }
  assert_eq!(uri.path(),"/v1/login");state.logins+=1;
  if state.mode==9{return (axum::http::StatusCode::FORBIDDEN,axum::Json(json!({"error":"This is a temporary password. Choose a new password to finish signing in.","code":"password_change_required"}))).into_response();}
  if state.mode==3{return (axum::http::StatusCode::UNAUTHORIZED,axum::Json(json!({"error":"Incorrect username or password."}))).into_response();}
  axum::Json(session()).into_response()
 }
 async fn unavailable_session(axum::extract::State(state):axum::extract::State<Arc<Mutex<Script>>>,headers:axum::http::HeaderMap)->impl axum::response::IntoResponse{
  assert_eq!(headers.get("authorization").unwrap().to_str().unwrap(),format!("Bearer {}","a".repeat(64)));
  let mut state=state.lock().await;state.sessions+=1;
  (axum::http::StatusCode::TOO_MANY_REQUESTS,axum::Json(json!({"error":if state.mode==6{"Sign-in is busy. Please try again in a moment."}else{"Too many attempts. Please try again later."}})))
 }
 async fn server(mode:u8)->(Manager,Arc<Mutex<Script>>,tokio::task::JoinHandle<()>){
  let state=Arc::new(Mutex::new(Script{mode,..Script::default()}));
  let app=axum::Router::new().route("/v1/session",axum::routing::get(unavailable_session)).fallback(mock).with_state(state.clone());
  let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let address=listener.local_addr().unwrap();
  let task=tokio::spawn(async move{axum::serve(listener,app).await.unwrap();});
  let mut manager=Manager::disabled();manager.service=format!("http://{address}");(manager,state,task)
 }
 #[tokio::test]async fn new_profile_waits_through_several_busy_answers(){let(manager,state,task)=server(8).await;let candidate=manager.authenticate(None,"TestBuilder","test-only-password",true).await.unwrap();assert_eq!(candidate.saved.username,"TestBuilder");let s=state.lock().await;assert_eq!((s.challenges,s.registers,s.logins),(4,4,0));task.abort();}
 #[tokio::test]async fn temporary_password_asks_for_a_new_one_then_signs_in(){let(manager,state,task)=server(9).await;
  let err=manager.authenticate(None,"TestBuilder","TEMP-CODE-1234",false).await.err().unwrap().downcast::<AccountError>().unwrap();assert_eq!(err.code,"password_change_required");
  assert!(manager.complete_password_reset(None,"TestBuilder","TEMP-CODE-1234","short").await.is_err());
  assert!(manager.complete_password_reset(None,"TestBuilder","TEMP-CODE-1234","TEMP-CODE-1234").await.is_err());
  let candidate=manager.complete_password_reset(None,"TestBuilder","TEMP-CODE-1234","brand-new-password").await.unwrap();assert_eq!(candidate.saved.username,"TestBuilder");assert!(candidate.saved.token.is_some());
  let s=state.lock().await;assert_eq!((s.logins,s.registers),(1,100));task.abort();}
 #[tokio::test]async fn busy_password_attempt_gets_a_fresh_single_use_proof(){let(manager,state,task)=server(1).await;let candidate=manager.authenticate(None,"TestBuilder","test-only-password",true).await.unwrap();assert_eq!(candidate.saved.username,"TestBuilder");let s=state.lock().await;assert_eq!((s.challenges,s.registers,s.logins),(2,2,0));task.abort();}
 #[tokio::test]async fn lost_registration_reply_recovers_by_login_without_creating_again(){let(manager,state,task)=server(2).await;let candidate=manager.authenticate(None,"TestBuilder","test-only-password",true).await.unwrap();assert_eq!(candidate.saved.id,"12345678-1234-4234-8234-123456789abc");let s=state.lock().await;assert_eq!((s.challenges,s.registers,s.logins),(2,1,1));task.abort();}
 #[tokio::test]async fn conflicting_username_does_not_grant_access_with_a_wrong_password(){let(manager,state,task)=server(3).await;let error=manager.authenticate(None,"TestBuilder","test-only-wrong-password",true).await.err().unwrap();assert_eq!(error.downcast_ref::<AccountError>().unwrap().status,409);let s=state.lock().await;assert_eq!((s.challenges,s.registers,s.logins),(2,1,1));task.abort();}
 #[tokio::test]async fn exhausted_quota_and_host_rate_limits_are_not_retried_or_replayed(){for mode in [4,5]{let(manager,state,task)=server(mode).await;let error=manager.authenticate(None,"TestBuilder","test-only-password",true).await.err().unwrap();let error=error.downcast_ref::<AccountError>().unwrap();assert_eq!(error.status,429);assert_eq!(error.code,"rate_limited");let s=state.lock().await;assert_eq!((s.challenges,s.registers,s.logins),(1,1,0));task.abort();}}
 #[tokio::test]async fn remembered_profile_still_opens_locally_when_the_service_is_busy_or_rate_limited(){for mode in [6,7]{
  let(manager,state,task)=server(mode).await;let id="12345678-1234-4234-8234-123456789abc";
  manager.registry.lock().await.profiles.insert(id.into(),Saved{id:id.into(),username:"TestBuilder".into(),user_id:"PC-2345-6789".into(),token:Some("a".repeat(64)),expires_at:now()+86400000,appearance:Value::Null,ui_migrated:true});
  let candidate=manager.authenticate(Some(id),"","",false).await.unwrap();assert!(candidate.offline);assert_eq!(candidate.saved.id,id);assert!(manager.registry.lock().await.profiles[id].token.is_some());assert_eq!(state.lock().await.sessions,if mode==6{2}else{1});task.abort();
 }}
 #[tokio::test]async fn guest_data_is_durable_separate_and_never_claims_legacy_data_or_syncs(){
  let root=std::env::temp_dir().join(format!("plazcode-guest-{}",hex(&random(8).unwrap())));private_dir(&root).unwrap();std::fs::write(root.join("memory.json"),b"original account data").unwrap();
  let mut manager=Manager::disabled();manager.root=root.clone();manager.file=root.join("accounts.v1.json");
  let first=manager.enter_guest().await.unwrap();assert!(first.guest);assert!(!first.owns_legacy_data&&!first.migrate_ui);
  let guest=root.join("profiles").join(GUEST_ID);assert!(!guest.join("memory.json").exists());std::fs::write(guest.join("memory.json"),b"guest memory").unwrap();
  assert!(manager.cloud_read().await.is_err());assert!(manager.cloud_write(0,json!({})).await.is_err());manager.acknowledge_ui().await.unwrap();manager.cache_appearance(json!({})).await.unwrap();manager.lock();
  let second=manager.enter_guest().await.unwrap();assert_eq!(first.id,second.id);assert_ne!(first.epoch,second.epoch);assert_eq!(std::fs::read(guest.join("memory.json")).unwrap(),b"guest memory");assert_eq!(std::fs::read(root.join("memory.json")).unwrap(),b"original account data");
  assert!(manager.registry.lock().await.profiles.is_empty());assert!(manager.registry.lock().await.first_profile.is_none());assert!(!root.join("first-profile").exists());assert!(!manager.file.exists());std::fs::remove_dir_all(root).unwrap();
 }
 #[tokio::test]async fn banned_session_and_heartbeat_lock_out_without_offline_fallback(){
  async fn ban_mock(uri:axum::http::Uri)->axum::response::Response{
   use axum::response::IntoResponse;
   if uri.path()=="/v1/session"||uri.path()=="/v1/heartbeat"{
    return (axum::http::StatusCode::FORBIDDEN,axum::Json(json!({"error":"Account banned: Spam","code":"account_banned","banned":true,"reason":"Spam"}))).into_response();
   }
   (axum::http::StatusCode::NOT_FOUND,axum::Json(json!({"error":"not found"}))).into_response()
  }
  let app=axum::Router::new().fallback(ban_mock);
  let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let addr=listener.local_addr().unwrap();
  let task=tokio::spawn(async move{axum::serve(listener,app).await.unwrap();});
  let mut manager=Manager::disabled();manager.service=format!("http://{addr}");
  let id="12345678-1234-4234-8234-123456789abc";
  manager.registry.lock().await.profiles.insert(id.into(),Saved{id:id.into(),username:"BannedUser".into(),user_id:"PC-2345-6789".into(),token:Some("a".repeat(64)),expires_at:now()+86400000,appearance:Value::Null,ui_migrated:true});
  let err=manager.authenticate(Some(id),"","",false).await.err().unwrap();
  let ae=err.downcast_ref::<AccountError>().unwrap();
  assert_eq!(ae.status,403);assert_eq!(ae.code,"account_banned");
  assert!(manager.registry.lock().await.profiles[id].token.is_none());
  *manager.active.write().unwrap()=Some(Active{id:id.into(),username:"BannedUser".into(),user_id:"PC-2345-6789".into(),epoch:"ep1".into(),offline:false,guest:false,migrate_ui:false,owns_legacy_data:false,is_owner:false});
  manager.registry.lock().await.profiles.get_mut(id).unwrap().token=Some("b".repeat(64));
  let alive=manager.heartbeat("1.25.2",false).await.unwrap();
  assert!(!alive);
  assert!(manager.active().is_none());
  assert_eq!(manager.warning().as_deref(),Some("Account banned: Spam"));
  // Banned user cannot enter Guest mode or create a new profile.
  let guest_err=manager.enter_guest().await.err().unwrap().downcast::<AccountError>().unwrap();
  assert_eq!(guest_err.code,"account_banned");
  let reg_err=manager.authenticate(None,"AltAccount","test-only-password",true).await.err().unwrap().downcast::<AccountError>().unwrap();
  assert_eq!(reg_err.code,"account_banned");
  task.abort();
 }
 #[tokio::test]async fn remote_ban_without_prior_local_cache_blocks_guest_and_records_ban(){
  async fn remote_ban_mock(uri:axum::http::Uri)->axum::response::Response{
   use axum::response::IntoResponse;
   if uri.path()=="/v1/ban-status"{
    return axum::Json(json!({"ok":true,"banned":true,"terminated":false,"reason":"Banned remotely"})).into_response();
   }
   (axum::http::StatusCode::NOT_FOUND,axum::Json(json!({"error":"not found"}))).into_response()
  }
  let app=axum::Router::new().fallback(remote_ban_mock);
  let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let addr=listener.local_addr().unwrap();
  let task=tokio::spawn(async move{axum::serve(listener,app).await.unwrap();});
  let mut manager=Manager::disabled();manager.service=format!("http://{addr}");manager.key=[2;32];
  let err=manager.enter_guest().await.err().unwrap().downcast::<AccountError>().unwrap();
  assert_eq!(err.code,"account_banned");
  assert!(manager.registry.lock().await.device_ban.is_some());
  task.abort();
 }
 #[test]fn registration_username_censor_blocks_slurs_and_nsfw_but_allows_mild_curses_and_benign_words(){
  for ok_name in ["BuilderOne","RobloxTycoon","AnalyticsPro","TherapistAlex","SpicyDev","Peacock99","FuckYeahDev","Shit Happens".replace(" ","_").as_str(),"DamnGoodUI","HelloWorld"]{
   assert!(is_appropriate_username(ok_name),"expected allowed: {ok_name}");
  }
  for bad_name in ["BadSlurNigger","Faggot123","PornStar99","HentaiKing","BadCoonGuy","NaziDev","PedoBear1"]{
   assert!(!is_appropriate_username(bad_name),"expected blocked: {bad_name}");
  }
 }
}

#[cfg(test)]mod reset_request_tests{
 use super::*;
 use std::sync::Arc;
 #[derive(Default)]struct Fake{status:String,finished:u32,cancelled:u32,requests:u32}
 async fn handler(axum::extract::State(fake):axum::extract::State<Arc<Mutex<Fake>>>,uri:axum::http::Uri,body:Option<axum::Json<Value>>)->axum::response::Response{
  use axum::response::IntoResponse;let body=body.map(|b|b.0).unwrap_or(Value::Null);let mut f=fake.lock().await;
  let secret="5".repeat(64);let id="a".repeat(32);
  match uri.path(){
   "/v1/challenge"=>axum::Json(json!({"id":"1".repeat(48),"bits":4})).into_response(),
   "/v1/password/reset-request"=>{f.requests+=1;assert_eq!(body["username"],"ForgotPass");assert_eq!(body["note"],"Discord: me");f.status="pending".into();(axum::http::StatusCode::CREATED,axum::Json(json!({"ok":true,"secret":secret,"request":{"id":id,"username":"ForgotPass","status":"pending","created_at":1,"expires_at":2}}))).into_response()},
   "/v1/password/reset-status"=>{assert_eq!(body["requests"][0]["secret"],secret);axum::Json(json!({"ok":true,"requests":[{"id":id,"username":"ForgotPass","status":f.status,"created_at":1,"expires_at":3,"deny_reason":if f.status=="denied"{"Not verified"}else{""}}]})).into_response()},
   "/v1/password/reset-cancel"=>{f.cancelled+=1;axum::Json(json!({"ok":true})).into_response()},
   "/v1/password/reset-finish"=>{f.finished+=1;assert_eq!(body["secret"],secret);assert_eq!(body["new_password"],"brand-new-password");axum::Json(json!({"profile":{"id":"12345678-1234-4234-8234-123456789abc","username":"ForgotPass","user_id":"PC-2345-6789"},"token":"b".repeat(64),"expires_at":now()+86400000})).into_response()},
   other=>panic!("unexpected {other}"),
  }
 }
 async fn server()->(Manager,Arc<Mutex<Fake>>,tokio::task::JoinHandle<()>){
  let fake=Arc::new(Mutex::new(Fake::default()));
  let app=axum::Router::new().fallback(handler).with_state(fake.clone());
  let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let address=listener.local_addr().unwrap();
  let task=tokio::spawn(async move{axum::serve(listener,app).await.unwrap();});
  let mut manager=Manager::disabled();manager.service=format!("http://{address}");(manager,fake,task)
 }
 #[tokio::test]async fn request_waits_then_approval_lets_this_computer_set_a_new_password(){
  let(manager,fake,task)=server().await;
  let sent=manager.request_reset("ForgotPass","Discord: me").await.unwrap();assert_eq!(sent["status"],"pending");
  assert!(!manager.portal().await.to_string().contains(&"5".repeat(64)),"the secret never reaches the UI");
  let dup=manager.request_reset("ForgotPass","Discord: me").await.err().unwrap().downcast::<AccountError>().unwrap();assert_eq!(dup.code,"reset_request_exists");
  assert_eq!(fake.lock().await.requests,1,"a second request is refused on this computer before reaching the service");
  assert_eq!(manager.refresh_reset_requests().await.unwrap()[0]["status"],"pending");
  fake.lock().await.status="approved".into();
  assert_eq!(manager.refresh_reset_requests().await.unwrap()[0]["status"],"approved");
  assert!(manager.finish_reset(&"a".repeat(32),"short").await.is_err());
  let candidate=manager.finish_reset(&"a".repeat(32),"brand-new-password").await.unwrap();assert_eq!(candidate.saved.username,"ForgotPass");assert!(candidate.saved.token.is_some());
  assert_eq!(manager.reset_requests().await,json!([]),"a finished request is forgotten");
  assert_eq!(fake.lock().await.finished,1);task.abort();
 }
 #[tokio::test]async fn cancel_allows_a_new_request_and_denials_show_once(){
  let(manager,fake,task)=server().await;
  manager.request_reset("ForgotPass","Discord: me").await.unwrap();
  manager.cancel_reset(&"a".repeat(32)).await.unwrap();assert_eq!(fake.lock().await.cancelled,1);assert_eq!(manager.reset_requests().await,json!([]));
  manager.request_reset("ForgotPass","Discord: me").await.unwrap();assert_eq!(fake.lock().await.requests,2);
  fake.lock().await.status="denied".into();
  let shown=manager.refresh_reset_requests().await.unwrap();assert_eq!(shown[0]["status"],"denied");assert_eq!(shown[0]["deny_reason"],"Not verified");
  assert_eq!(manager.reset_requests().await,json!([]),"a denial is shown once, then forgotten");
  task.abort();
 }
}

#[cfg(test)]mod legacy_move_tests{
 use super::*;
 use std::sync::Arc;
 #[derive(Default)]struct Seen{challenges:u64,logins:u32,moves:u32,legacy_down:bool}
 const OLD_ID:&str="0b9a4c1e-7f2d-4a53-9c1d-5e6f7a8b9c0d";
 fn challenge(state:&mut Seen)->axum::response::Response{use axum::response::IntoResponse;state.challenges+=1;axum::Json(json!({"id":format!("{:048x}",state.challenges),"bits":8})).into_response()}
 fn session(token:&str)->Value{json!({"profile":{"id":OLD_ID,"username":"OldPlayer","user_id":"PC-ABCD-2345","is_owner":false},"token":token,"expires_at":now()+86400000})}
 async fn old_service(axum::extract::State(state):axum::extract::State<Arc<Mutex<Seen>>>,uri:axum::http::Uri,axum::Json(body):axum::Json<Value>)->axum::response::Response{
  use axum::response::IntoResponse;let mut state=state.lock().await;
  if state.legacy_down{return (axum::http::StatusCode::BAD_GATEWAY,axum::response::Html("gone")).into_response();}
  if uri.path()=="/v1/challenge"{return challenge(&mut state);}
  assert_eq!(uri.path(),"/v1/login");state.logins+=1;
  if body["username"]=="OldPlayer"&&body["password"]=="old-password-123"{return axum::Json(session(&"b".repeat(64))).into_response();}
  (axum::http::StatusCode::UNAUTHORIZED,axum::Json(json!({"error":"Incorrect username or password."}))).into_response()
 }
 async fn new_service(axum::extract::State(state):axum::extract::State<Arc<Mutex<Seen>>>,uri:axum::http::Uri,axum::Json(body):axum::Json<Value>)->axum::response::Response{
  use axum::response::IntoResponse;let mut state=state.lock().await;
  if uri.path()=="/v1/challenge"{return challenge(&mut state);}
  if uri.path()=="/v1/migrate-legacy"{
   state.moves+=1;assert_eq!(body["legacy_token"].as_str().unwrap(),"b".repeat(64));assert_eq!(body["password"],"old-password-123");
   return (axum::http::StatusCode::CREATED,axum::Json(session(&"c".repeat(64)))).into_response();
  }
  assert_eq!(uri.path(),"/v1/login");
  (axum::http::StatusCode::UNAUTHORIZED,axum::Json(json!({"error":"Incorrect username or password."}))).into_response()
 }
 async fn pair()->(Manager,Arc<Mutex<Seen>>,Arc<Mutex<Seen>>,Vec<tokio::task::JoinHandle<()>>){
  let old=Arc::new(Mutex::new(Seen::default()));let new=Arc::new(Mutex::new(Seen::default()));
  let mut tasks=Vec::new();let mut addresses=Vec::new();
  for (state,is_old) in [(old.clone(),true),(new.clone(),false)]{
   let app=if is_old{axum::Router::new().fallback(old_service).with_state(state)}else{axum::Router::new().fallback(new_service).with_state(state)};
   let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();addresses.push(listener.local_addr().unwrap());
   tasks.push(tokio::spawn(async move{axum::serve(listener,app).await.unwrap();}));
  }
  let mut manager=Manager::disabled();manager.legacy_service=format!("http://{}",addresses[0]);manager.service=format!("http://{}",addresses[1]);
  (manager,old,new,tasks)
 }
 #[tokio::test]async fn old_profile_signs_in_and_is_moved_with_the_same_password(){
  let(manager,old,new,tasks)=pair().await;
  let candidate=manager.authenticate(None,"OldPlayer","old-password-123",false).await.unwrap();
  assert_eq!(candidate.saved.id,OLD_ID);assert_eq!(candidate.saved.user_id,"PC-ABCD-2345");assert_eq!(candidate.saved.token.as_deref(),Some("c".repeat(64).as_str()));
  assert_eq!((old.lock().await.logins,new.lock().await.moves),(1,1));
  // Choosing the saved profile (same ID) works too.
  assert!(manager.authenticate(Some(OLD_ID),"OldPlayer","old-password-123",false).await.is_ok());
  for task in tasks{task.abort();}
 }
 #[tokio::test]async fn wrong_password_or_unknown_name_keeps_the_normal_answer_and_moves_nothing(){
  let(manager,_old,new,tasks)=pair().await;
  for name in ["OldPlayer","NobodyHere"]{
   let error=manager.authenticate(None,name,"wrong-password-123",false).await.err().unwrap().downcast::<AccountError>().unwrap();
   assert_eq!(error.code,"password_required");
  }
  assert_eq!(new.lock().await.moves,0);
  for task in tasks{task.abort();}
 }
 #[tokio::test]async fn old_service_being_down_keeps_the_normal_answer(){
  let(manager,old,new,tasks)=pair().await;old.lock().await.legacy_down=true;
  let error=manager.authenticate(None,"OldPlayer","old-password-123",false).await.err().unwrap().downcast::<AccountError>().unwrap();
  assert_eq!(error.code,"password_required");assert_eq!(new.lock().await.moves,0);
  for task in tasks{task.abort();}
 }
 #[tokio::test]async fn creating_a_profile_never_looks_at_the_old_service(){
  let(manager,old,_new,tasks)=pair().await;
  let _=manager.authenticate(None,"OldPlayer","old-password-123",true).await;
  assert_eq!(old.lock().await.logins,0);
  for task in tasks{task.abort();}
 }
}
