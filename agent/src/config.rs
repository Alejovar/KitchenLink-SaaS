use serde::Deserialize;
use std::{env, fs, net::SocketAddr, path::PathBuf};

#[derive(Clone, Deserialize)]
pub struct Config {
    pub tenant_id: String,
    pub branch_id: i64,
    pub cloud_api_base: String,
    pub listen_addr: SocketAddr,
    pub data_dir: PathBuf,
    pub static_dir: PathBuf,
    pub cognito_issuer: String,
    pub cognito_client_id: String,
    #[serde(default)]
    pub allow_offline_payments: bool,
    #[serde(default = "default_grace")]
    pub offline_auth_grace_hours: u64,
    #[serde(default = "default_health")]
    pub cloud_health_path: String,
}
fn default_grace() -> u64 {
    8
}
fn default_health() -> String {
    "/health".into()
}
impl Config {
    pub fn load() -> Result<Self, Box<dyn std::error::Error>> {
        let file = env::var("KL_AGENT_CONFIG").unwrap_or_else(|_| "agent/config.toml".into());
        let mut c: Self = toml::from_str(&fs::read_to_string(file)?)?;
        macro_rules! override_string {
            ($key:literal, $field:ident) => {
                if let Ok(v) = env::var($key) {
                    c.$field = v;
                }
            };
        }
        override_string!("KL_AGENT_TENANT_ID", tenant_id);
        override_string!("KL_AGENT_CLOUD_API_BASE", cloud_api_base);
        override_string!("KL_AGENT_COGNITO_ISSUER", cognito_issuer);
        override_string!("KL_AGENT_COGNITO_CLIENT_ID", cognito_client_id);
        override_string!("KL_AGENT_CLOUD_HEALTH_PATH", cloud_health_path);
        if let Ok(v) = env::var("KL_AGENT_BRANCH_ID") {
            c.branch_id = v.parse()?;
        }
        if let Ok(v) = env::var("KL_AGENT_LISTEN_ADDR") {
            c.listen_addr = v.parse()?;
        }
        if let Ok(v) = env::var("KL_AGENT_DATA_DIR") {
            c.data_dir = v.into();
        }
        if let Ok(v) = env::var("KL_AGENT_STATIC_DIR") {
            c.static_dir = v.into();
        }
        if let Ok(v) = env::var("KL_AGENT_ALLOW_OFFLINE_PAYMENTS") {
            c.allow_offline_payments = v.parse()?;
        }
        if let Ok(v) = env::var("KL_AGENT_OFFLINE_AUTH_GRACE_HOURS") {
            c.offline_auth_grace_hours = v.parse()?;
        }
        if c.tenant_id.is_empty()
            || c.branch_id <= 0
            || c.cloud_api_base.is_empty()
            || c.cognito_issuer.is_empty()
            || c.cognito_client_id.is_empty()
        {
            return Err("configuración incompleta".into());
        }
        Ok(c)
    }
}
