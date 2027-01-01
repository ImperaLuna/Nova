use std::time::Duration;
use ureq::Body;
use ureq::http::Response;

const TIMEOUT: Duration = Duration::from_secs(10);
const USER_AGENT: &str = concat!("nova/", env!("CARGO_PKG_VERSION"));

pub fn get(url: &str) -> Result<Response<Body>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .https_only(true)
        .user_agent(USER_AGENT)
        .build()
        .into();
    agent.get(url).call().map_err(|e| format!("can't download {url}: {e}"))
}

pub fn read(mut response: Response<Body>, url: &str, max_bytes: u64) -> Result<Vec<u8>, String> {
    response.body_mut().with_config().limit(max_bytes).read_to_vec().map_err(|e| format!("can't download {url}: {e}"))
}
