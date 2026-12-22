//! Generation profiles and private credentials. Never mix with embedding identity.
//! Keys default to session-only; remembering one explicitly stores unencrypted
//! local credentials in a separate private file, not in model-settings.json.
use anyhow::{ensure, Result};
use labui_core::Config;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeMap, io::Write, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider { Lmstudio, Openai, Anthropic, Alibaba, OpenaiCompatible }
impl Provider {
    pub const ALL: [Self; 5] = [Self::Lmstudio, Self::Openai, Self::Anthropic, Self::Alibaba, Self::OpenaiCompatible];
    pub fn id(self) -> &'static str {
        match self { Self::Lmstudio=>"lmstudio", Self::Openai=>"openai", Self::Anthropic=>"anthropic",
            Self::Alibaba=>"alibaba", Self::OpenaiCompatible=>"openai_compatible" }
    }
    pub fn label(self) -> &'static str {
        match self { Self::Lmstudio=>"LM Studio", Self::Openai=>"OpenAI", Self::Anthropic=>"Anthropic Claude",
            Self::Alibaba=>"Alibaba / Qwen", Self::OpenaiCompatible=>"OpenAI-compatible API" }
    }
    pub fn cloud(self) -> bool { self != Self::Lmstudio }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub provider: Provider,
    pub base_url: String,
    pub model: String,
    pub max_output_tokens: u32,
    pub send_sampling: bool,
    pub structured_output: String,
    pub allow_cloud_context: bool,
    pub allow_background: bool,
}
impl Profile {
    pub fn default_for(provider: Provider, cfg: &Config) -> Self {
        Self {
            provider,
            base_url: match provider {
                Provider::Lmstudio=>cfg.lm_studio_url.clone(),
                Provider::Openai=>"https://api.openai.com/v1".into(),
                Provider::Anthropic=>"https://api.anthropic.com/v1".into(),
                Provider::Alibaba=>"https://dashscope-intl.aliyuncs.com/compatible-mode/v1".into(),
                Provider::OpenaiCompatible=>String::new(),
            },
            model: if provider.cloud() { String::new() } else { cfg.setting("LM_STUDIO_MODEL",&cfg.setting("RAG_GEN_MODEL","")) },
            max_output_tokens: 4096, send_sampling: false,
            structured_output: if provider==Provider::Alibaba { "json_object" } else { "json_schema" }.into(),
            allow_cloud_context: false, allow_background: false,
        }
    }
    pub fn validate(&self) -> Result<()> {
        for field in [&self.base_url,&self.model] {
            ensure!(field.len()<=4096 && !field.chars().any(char::is_control), "Invalid endpoint or model ID");
        }
        ensure!((64..=65536).contains(&self.max_output_tokens),"Output token limit must be 64–65536");
        ensure!(matches!(self.structured_output.as_str(),"json_schema"|"json_object"),"Unsupported structured-output mode");
        let url=reqwest::Url::parse(self.base_url.trim()).map_err(|_|anyhow::anyhow!("Enter a valid API base URL"))?;
        ensure!(url.host_str().is_some() && url.username().is_empty() && url.password().is_none()
            && url.query().is_none() && url.fragment().is_none(),"Base URL must not contain credentials, a query or fragment");
        let loopback=url.host_str().is_some_and(|h|h=="localhost" || h.trim_matches(['[',']']).parse::<std::net::IpAddr>().is_ok_and(|ip|ip.is_loopback()));
        ensure!(url.scheme()=="https" || (url.scheme()=="http" && (!self.provider.cloud() || loopback)),
            "Cloud APIs require HTTPS (HTTP is allowed only for an explicit loopback gateway)");
        ensure!(!url.path().ends_with("/chat/completions") && !url.path().ends_with("/messages") && !url.path().ends_with("/models"),
            "Enter the API base URL, not the chat/messages/models request URL");
        // These subscriptions allow coding tools/supported agents, but explicitly
        // exclude custom application backends such as this research service.
        if self.provider.cloud() {
            let host=url.host_str().unwrap_or("");
            ensure!(!host.contains("token-plan") && !host.starts_with("coding.") && !host.starts_with("coding-intl."),
                "Alibaba Token/Coding Plan endpoints support coding tools and approved agents, not custom application backends such as LabUI. Use a regular DashScope API endpoint.");
        }
        Ok(())
    }
}

// Deliberately no Debug implementation for any type containing credentials.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PrivateProfile {
    profile: Profile,
    #[serde(default)] api_key: Option<String>,
    #[serde(default)] remember_key: bool,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenerationStore {
    version: u32,
    active_provider: Provider,
    profiles: BTreeMap<Provider, PrivateProfile>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenerationUpdate {
    pub profile: Profile,
    #[serde(default)] pub api_key: Option<String>,
    #[serde(default)] pub clear_key: bool,
    #[serde(default)] pub remember_key: bool,
    #[serde(default = "yes")] pub activate: bool,
}
fn yes() -> bool { true }
impl GenerationStore {
    pub fn new() -> Self { Self { version:1, active_provider:Provider::Lmstudio, profiles:BTreeMap::new() } }
    pub fn path(cfg: &Config) -> PathBuf { cfg.data_dir.join(".credentials/generation.json") }
    pub fn load(cfg: &Config) -> Result<Self> {
        let mut store = Self::load_saved(cfg)?;
        if std::env::var_os("LABUI_SUBSCRIBER_WORKER").is_some() {
            let provider = Provider::OpenaiCompatible;
            let mut profile = Profile::default_for(provider, cfg);
            profile.base_url = "https://inference.altare.global/v1".into();
            profile.model = std::env::var("LABUI_CHAT_MODEL")?;
            let key = std::env::var("LABUI_AI_KEY")?;
            validate_key(&key)?;
            profile.validate()?;
            if let Some(previous) = store.profiles.get(&provider) {
                profile.max_output_tokens = previous.profile.max_output_tokens;
                profile.structured_output = previous.profile.structured_output.clone();
                profile.send_sampling = previous.profile.send_sampling;
                profile.allow_cloud_context = previous.profile.allow_cloud_context;
                profile.allow_background = previous.profile.allow_background;
            }
            store.active_provider = provider;
            store.profiles.insert(provider, PrivateProfile { profile, api_key:Some(key), remember_key:false });
        }
        Ok(store)
    }
    fn load_saved(cfg: &Config) -> Result<Self> {
        if !cfg.standalone { return Ok(Self::new()); }
        let path=Self::path(cfg);
        if let Ok(meta)=std::fs::symlink_metadata(&path) {
            ensure!(!meta.file_type().is_symlink(),"Private generation settings must not be a symlink");
        }
        if let Ok(meta)=std::fs::symlink_metadata(path.parent().unwrap()) {
            ensure!(meta.is_dir()&&!meta.file_type().is_symlink(),"Private credentials directory must not be a symlink");
        }
        let bytes=match std::fs::read(&path) {
            Ok(v)=>v, Err(e) if e.kind()==std::io::ErrorKind::NotFound=>return Ok(Self::new()),
            Err(_)=>anyhow::bail!("Cannot read private generation settings"),
        };
        ensure!(bytes.len()<=256*1024,"Private generation settings are too large");
        let store: Self=serde_json::from_slice(&bytes).map_err(|_|anyhow::anyhow!("Invalid private generation settings file"))?;
        ensure!(store.version==1,"Unsupported generation settings version");
        for (provider,value) in &store.profiles {
            ensure!(*provider==value.profile.provider,"Generation provider profile mismatch");
            value.profile.validate()?;
            if let Some(key)=&value.api_key { validate_key(key)?; }
        }
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            ensure!(std::fs::metadata(path)?.permissions().mode()&0o077==0,
                "Private generation settings must have owner-only file permissions (0600)");
        }
        Ok(store)
    }
    pub fn active(&self) -> Provider { self.active_provider }
    pub fn profile(&self, provider: Provider, cfg: &Config) -> Profile {
        let mut p=self.profiles.get(&provider).map(|v|v.profile.clone()).unwrap_or_else(||Profile::default_for(provider,cfg));
        if provider==Provider::Lmstudio { p.base_url=cfg.lm_studio_url.clone(); }
        p
    }
    pub(crate) fn key(&self, provider: Provider) -> Option<String> {
        self.profiles.get(&provider).and_then(|p|p.api_key.clone())
    }
    pub fn public(&self, cfg: &Config) -> Value {
        let profiles:Vec<Value>=Provider::ALL.into_iter().map(|provider| {
            let item=self.profiles.get(&provider);
            let key_present=item.and_then(|p|p.api_key.as_ref()).is_some();
            json!({"profile":self.profile(provider,cfg),"label":provider.label(),"key_present":key_present,
                "credential_storage":if !key_present {"none"} else if item.is_some_and(|p|p.remember_key) {"local_file"} else {"session"},
                "remember_key":item.is_some_and(|p|p.remember_key)})
        }).collect();
        json!({"active_provider":self.active_provider,"profiles":profiles,
            "editable":cfg.standalone&&cfg.allow_writes,
            "credential_note":"Keys stay in the engine and are never returned to the browser. Remembered keys are stored locally, unencrypted; protect the app-data folder and backups."})
    }
    /// Prepare a new immutable snapshot; callers persist it before publication.
    pub fn updated(&self, cfg: &Config, mut update: GenerationUpdate) -> Result<Self> {
        update.profile.base_url=update.profile.base_url.trim().trim_end_matches('/').to_string();
        update.profile.model=update.profile.model.trim().to_string();
        if update.profile.provider==Provider::Lmstudio { update.profile.base_url=cfg.lm_studio_url.clone(); }
        if std::env::var_os("LABUI_SUBSCRIBER_WORKER").is_some() {
            ensure!(update.profile.provider == Provider::OpenaiCompatible &&
                update.profile.base_url == "https://inference.altare.global/v1" &&
                update.profile.model == std::env::var("LABUI_CHAT_MODEL")? &&
                update.api_key.as_deref().unwrap_or("").is_empty() && !update.clear_key && !update.remember_key,
                "The subscription manages the provider, model and credentials.");
        }
        update.profile.validate()?;
        ensure!(!(update.clear_key && update.api_key.as_ref().is_some_and(|k|!k.trim().is_empty())),
            "Choose either a new API key or clear key, not both");
        let provider=update.profile.provider;
        let old=self.profiles.get(&provider);
        let supplied=update.api_key.filter(|k|!k.trim().is_empty()).map(|k|k.trim().to_string());
        if let Some(key)=&supplied { validate_key(key)?; }
        ensure!(supplied.is_some() || update.clear_key || old.is_none_or(|p|
            p.profile.base_url==update.profile.base_url || p.api_key.is_none()),
            "Re-enter or clear the API key when changing the endpoint; a saved key is never sent to a different endpoint automatically");
        let api_key=if !provider.cloud() || update.clear_key { None } else { supplied.or_else(||old.and_then(|p|p.api_key.clone())) };
        if update.activate && provider.cloud() && !update.clear_key
            && (self.active_provider!=provider || update.profile.allow_cloud_context) {
            ensure!(api_key.is_some(),"Enter an API key for this provider");
            ensure!(!update.profile.model.is_empty(),"Choose or enter a generation model ID");
            ensure!(update.profile.allow_cloud_context,"Consent is required before sending prompts and research context to a cloud provider");
        }
        let mut next=self.clone();
        next.profiles.insert(provider,PrivateProfile { profile:update.profile,api_key,remember_key:update.remember_key });
        if update.activate { next.active_provider=provider; }
        Ok(next)
    }
    pub fn persist(&self, cfg: &Config) -> Result<()> {
        ensure!(cfg.standalone && cfg.allow_writes,"Generation settings require a writable independent library");
        let path=Self::path(cfg); let parent=path.parent().unwrap();
        std::fs::create_dir_all(parent)?;
        let meta=std::fs::symlink_metadata(parent)?;
        ensure!(meta.is_dir()&&!meta.file_type().is_symlink(),"Private credentials directory must not be a symlink");
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(parent,std::fs::Permissions::from_mode(0o700))?;
        }
        let mut disk=self.clone();
        for p in disk.profiles.values_mut() { if !p.remember_key { p.api_key=None; } }
        let mut file=tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer_pretty(file.as_file_mut(),&disk)?;
        file.write_all(b"\n")?; file.as_file().sync_all()?;
        file.persist(path)?;
        Ok(())
    }
}
fn validate_key(key: &str) -> Result<()> {
    ensure!(!key.is_empty() && key.len()<=8192 && key.is_ascii() && !key.chars().any(|c|c.is_control()||c.is_whitespace()),
        "API key must be non-empty ASCII without spaces or control characters");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (tempfile::TempDir,Config) {
        let root=tempfile::tempdir().unwrap();
        let mut cfg=Config::standalone(root.path().join("library"));cfg.allow_writes=true;
        (root,cfg)
    }
    fn update(cfg:&Config,remember:bool) -> GenerationUpdate {
        let mut p=Profile::default_for(Provider::Openai,cfg);
        p.model="fixture-chat".into();p.allow_cloud_context=true;
        GenerationUpdate {profile:p,api_key:Some("fixture-key-never-in-public-output".into()),clear_key:false,remember_key:remember,activate:true}
    }
    #[test]
    fn session_keys_are_not_persisted_and_public_snapshots_are_redacted() {
        let (_root,cfg)=fixture();
        let store=GenerationStore::new().updated(&cfg,update(&cfg,false)).unwrap();
        assert!(!store.public(&cfg).to_string().contains("fixture-key-never"));
        store.persist(&cfg).unwrap();
        assert!(!std::fs::read_to_string(GenerationStore::path(&cfg)).unwrap().contains("fixture-key-never"));
        let loaded=GenerationStore::load(&cfg).unwrap();
        assert_eq!(loaded.active(),Provider::Openai);
        assert!(loaded.key(Provider::Openai).is_none(),"Restart must not silently reuse a session credential");
        assert!(GenerationClientCheck::ready(&cfg,&loaded).is_err());
    }
    struct GenerationClientCheck;
    impl GenerationClientCheck {
        fn ready(cfg:&Config,store:&GenerationStore)->Result<()> {crate::generation::GenerationClient::from_store(cfg,store).ensure_ready()}
    }
    #[test]
    fn explicit_remember_is_private_atomic_and_clear_removes_the_key() {
        let (_root,cfg)=fixture();
        let store=GenerationStore::new().updated(&cfg,update(&cfg,true)).unwrap();
        store.persist(&cfg).unwrap();
        let loaded=GenerationStore::load(&cfg).unwrap();
        assert_eq!(loaded.key(Provider::Openai).as_deref(),Some("fixture-key-never-in-public-output"));
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(GenerationStore::path(&cfg)).unwrap().permissions().mode()&0o777,0o600);
            assert_eq!(std::fs::metadata(GenerationStore::path(&cfg).parent().unwrap()).unwrap().permissions().mode()&0o777,0o700);
        }
        let mut clear=update(&cfg,true);clear.api_key=None;clear.clear_key=true;
        let next=loaded.updated(&cfg,clear).unwrap();next.persist(&cfg).unwrap();
        assert_eq!(next.active(),Provider::Openai,"Clearing a key must not silently switch providers");
        assert!(next.key(Provider::Openai).is_none());
        assert!(!std::fs::read_to_string(GenerationStore::path(&cfg)).unwrap().contains("fixture-key-never"));
    }
    #[test]
    fn endpoint_changes_cannot_reuse_a_key_and_cloud_activation_requires_consent() {
        let (_root,cfg)=fixture();
        let mut input=update(&cfg,false);input.profile.allow_cloud_context=false;
        assert!(GenerationStore::new().updated(&cfg,input).is_err());
        let store=GenerationStore::new().updated(&cfg,update(&cfg,false)).unwrap();
        let mut input=update(&cfg,false);input.api_key=None;input.profile.base_url="https://different.example/v1".into();
        let error=store.updated(&cfg,input).err().unwrap().to_string();
        assert!(!error.contains("fixture-key"));assert!(error.contains("Re-enter"));
        assert!(!GenerationStore::path(&cfg).exists());
        let mut withdraw=update(&cfg,false);withdraw.api_key=None;withdraw.profile.allow_cloud_context=false;
        let disconnected=store.updated(&cfg,withdraw).unwrap();
        assert!(GenerationClientCheck::ready(&cfg,&disconnected).is_err());
    }
    #[test]
    fn provider_keys_are_independent_and_invalid_endpoints_fail_before_storage() {
        let (_root,cfg)=fixture();
        let store=GenerationStore::new().updated(&cfg,update(&cfg,false)).unwrap();
        let mut other=update(&cfg,false);other.profile.provider=Provider::Anthropic;other.api_key=None;
        assert!(store.updated(&cfg,other).is_err(),"Never borrow another provider's credential");
        for base in ["file:///etc/passwd","http://cloud.example/v1","https://user:secret@example.com/v1",
            "https://api.openai.com/v1?key=private","https://api.openai.com/v1/chat/completions",
            "https://token-plan.ap-southeast-1.maas.aliyuncs.com/compatible-mode/v1",
            "https://coding-intl.dashscope.aliyuncs.com/v1"] {
            let mut bad=update(&cfg,false);bad.profile.base_url=base.into();
            assert!(store.updated(&cfg,bad).is_err(),"{base}");
        }
        let mut gateway=update(&cfg,false);gateway.profile.base_url="http://127.0.0.1:4321/v1".into();
        assert!(store.updated(&cfg,gateway).is_ok());
    }
    #[test]
    fn corrupt_or_world_readable_settings_fail_closed() {
        let (_root,cfg)=fixture();
        let path=GenerationStore::path(&cfg);std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path,"fixture-secret-not-valid-json").unwrap();
        let error=GenerationStore::load(&cfg).err().unwrap().to_string();
        assert!(!error.contains("fixture-secret"));
        GenerationStore::new().updated(&cfg,update(&cfg,true)).unwrap().persist(&cfg).unwrap();
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path,std::fs::Permissions::from_mode(0o644)).unwrap();
            assert!(GenerationStore::load(&cfg).is_err());
        }
    }
}
