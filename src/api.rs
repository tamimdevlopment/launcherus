// Matches the deployed launchery-api Worker.
use serde_json::{json, Value};
const BASE: &str = "https://launchery-api.launcherus.workers.dev/api/v1";

fn send(req: reqwest::blocking::RequestBuilder) -> Result<Value, String> {
    let res = req.send().map_err(|e| e.to_string())?;
    let ok = res.status().is_success();
    let body: Value = res.json().map_err(|e| e.to_string())?;
    if ok { return Ok(body); }
    Err(body["error"]["code"].as_str().unwrap_or("REQUEST_FAILED").to_string())
}
fn client() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build().expect("TLS init")
}
fn post(path: &str, body: Value) -> Result<Value, String> {
    send(client().post(format!("{BASE}{path}")).json(&body))
}
pub fn register(email: &str, password: &str, username: &str) -> Result<Value, String> {
    post("/auth/register", json!({"email":email,"password":password,"username":username}))
}
pub fn confirm(token: &str) -> Result<Value, String> {
    post("/auth/confirm-backup", json!({"confirmation_token":token,"saved":true}))
}
pub fn login(email: &str, password: &str) -> Result<Value, String> {
    post("/auth/login", json!({"email":email,"password":password}))
}
pub fn reset(email: &str, codes: &str, password: &str) -> Result<Value, String> {
    post("/auth/reset-password", json!({"email":email,"backup_codes":codes,"new_password":password}))
}
pub fn home() -> Result<Value, String> {
    send(client().get(format!("{BASE}/store/home")))
}
pub fn games(query: &str, sort: &str, company_id: Option<u64>) -> Result<Value, String> {
    let mut params = vec![("limit", "50".to_string()), ("sort", sort.to_string())];
    if !query.trim().is_empty() { params.push(("q", query.trim().to_string())); }
    if let Some(id) = company_id { params.push(("company_id", id.to_string())); }
    send(client().get(format!("{BASE}/store/games")).query(&params))
}
pub fn challenge(token: &str, game_id: u64) -> Result<Value, String> {
    send(client().post(format!("{BASE}/session/challenge")).bearer_auth(token).json(&json!({"game_id":game_id})))
}
pub fn complete(token: &str, nonce: &str, size_bytes: usize, started_at: u64, ended_at: u64, events_count: usize) -> Result<Value, String> {
    send(client().post(format!("{BASE}/session/complete")).bearer_auth(token).json(
        &json!({"nonce":nonce,"size_bytes":size_bytes,"started_at":started_at,"ended_at":ended_at,"events_count":events_count})))
}
/// PUT to the presigned URL with the headers the server signed.
pub fn upload(target: &Value, body: Vec<u8>) -> Result<(), String> {
    let url = target["url"].as_str().filter(|u| u.starts_with("https://")).ok_or("BAD_UPLOAD_URL")?;
    let mut req = client().put(url);
    if let Some(headers) = target["headers"].as_object() {
        for (name, value) in headers {
            if name.eq_ignore_ascii_case("content-length") { continue; } // set from the body
            req = req.header(name.as_str(), value.as_str().unwrap_or_default());
        }
    }
    req.body(body).send().and_then(|r| r.error_for_status()).map_err(|e| e.to_string())?;
    Ok(())
}
/// Permanently deletes the account and its library. Expects a JSON body back
/// (even an empty `{}`) so it goes through the same `send` path as everything else.
pub fn delete_account(token: &str) -> Result<Value, String> {
    send(client().delete(format!("{BASE}/auth/account")).bearer_auth(token))
}
pub fn library(token: &str) -> Result<Value, String> {
    send(client().get(format!("{BASE}/library")).bearer_auth(token))
}
pub fn decrypt_key(token: &str, id: u64) -> Result<Value, String> {
    send(client().get(format!("{BASE}/games/{id}/decrypt-key")).bearer_auth(token))
}
pub fn acquire(token: &str, id: u64) -> Result<Value, String> {
    send(client().post(format!("{BASE}/library/acquire")).bearer_auth(token).json(&json!({"game_id":id})))
}
pub fn download_links(token: &str, id: u64) -> Result<Value, String> {
    send(client().get(format!("{BASE}/games/{id}/download")).bearer_auth(token))
}
