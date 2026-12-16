//! 微软账号登录：设备码流程 + XBL/XSTS/Minecraft 链式认证。

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::types::Account;
use super::util::{http, now_ms};

pub const DEFAULT_CLIENT_ID: &str = "00000000402b5328";
pub const SCOPE: &str = "XboxLive.signin offline_access";

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: i64,
    pub interval: i64,
    #[serde(default)]
    pub message: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct MsResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<Account>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
}

fn client_id(custom: &str) -> String {
    if custom.trim().is_empty() {
        DEFAULT_CLIENT_ID.to_string()
    } else {
        custom.trim().to_string()
    }
}

pub async fn start_device_code(custom_client_id: &str) -> Result<DeviceCode, String> {
    let body = format!(
        "client_id={}&scope={}",
        client_id(custom_client_id),
        SCOPE.replace(' ', "%20")
    );
    let res = http()
        .post("https://login.microsoftonline.com/consumers/oauth2/v2.0/devicecode")
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
        .map_err(|e| format!("请求设备码失败：{e}"))?;
    if !res.status().is_success() {
        let status = res.status().as_u16();
        let text = res.text().await.unwrap_or_default();
        return Err(format!("设备码获取失败（HTTP {status}）：{text}"));
    }
    let value: serde_json::Value = res.json().await.map_err(|e| e.to_string())?;
    Ok(DeviceCode {
        device_code: value["device_code"].as_str().unwrap_or_default().to_string(),
        user_code: value["user_code"].as_str().unwrap_or_default().to_string(),
        verification_uri: value["verification_uri"]
            .as_str()
            .unwrap_or("https://microsoft.com/link")
            .to_string(),
        expires_in: value["expires_in"].as_i64().unwrap_or(900),
        interval: value["interval"].as_i64().unwrap_or(5),
        message: value["message"].as_str().unwrap_or_default().to_string(),
    })
}

#[derive(Default)]
struct TokenSet {
    access_token: String,
    refresh_token: String,
}

async fn request_token(custom_client_id: &str, params: &[(&str, &str)]) -> Result<Option<TokenSet>, String> {
    let mut form = vec![("client_id", client_id(custom_client_id))];
    form.extend(params.iter().map(|(k, v)| (*k, v.to_string())));
    let body = form
        .iter()
        .map(|(k, v)| format!("{}={}", k, urlencoding(v)))
        .collect::<Vec<_>>()
        .join("&");
    let res = http()
        .post("https://login.microsoftonline.com/consumers/oauth2/v2.0/token")
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
        .map_err(|e| format!("请求令牌失败：{e}"))?;
    let status = res.status();
    let value: serde_json::Value = res.json().await.unwrap_or(json!({}));
    if !status.is_success() {
        let err = value["error"].as_str().unwrap_or("unknown");
        if err == "authorization_pending" || err == "slow_down" {
            return Ok(None);
        }
        let desc = value["error_description"].as_str().unwrap_or("");
        return Err(format!("登录失败（{err}）{desc}"));
    }
    Ok(Some(TokenSet {
        access_token: value["access_token"].as_str().unwrap_or_default().to_string(),
        refresh_token: value["refresh_token"].as_str().unwrap_or_default().to_string(),
    }))
}

pub async fn poll_device_code(
    custom_client_id: &str,
    device_code: &str,
) -> Result<MsResult, String> {
    let token = request_token(
        custom_client_id,
        &[
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ("device_code", device_code),
        ],
    )
    .await?;
    match token {
        None => Ok(MsResult {
            ok: false,
            pending: Some(true),
            ..Default::default()
        }),
        Some(t) => {
            let account = login_chain(&t.access_token, &t.refresh_token).await?;
            Ok(MsResult {
                ok: true,
                username: Some(account.username.clone()),
                account: Some(account),
                ..Default::default()
            })
        }
    }
}

pub async fn complete_with_code(custom_client_id: &str, code: &str) -> Result<MsResult, String> {
    let token = request_token(
        custom_client_id,
        &[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", "http://localhost:25566/auth"),
        ],
    )
    .await?
    .ok_or_else(|| "授权码无效".to_string())?;
    let account = login_chain(&token.access_token, &token.refresh_token).await?;
    Ok(MsResult {
        ok: true,
        username: Some(account.username.clone()),
        account: Some(account),
        ..Default::default()
    })
}

pub async fn refresh(refresh_token: &str, custom_client_id: &str) -> Result<Account, String> {
    let token = request_token(
        custom_client_id,
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
        ],
    )
    .await?
    .ok_or_else(|| "刷新令牌失败".to_string())?;
    login_chain(&token.access_token, &token.refresh_token).await
}

async fn login_chain(ms_access: &str, refresh_token: &str) -> Result<Account, String> {
    // 1) Xbox Live
    let xbl: serde_json::Value = http()
        .post("https://user.auth.xboxlive.com/user/authenticate")
        .json(&json!({
            "Properties": {
                "AuthMethod": "RPS",
                "SiteName": "user.auth.xboxlive.com",
                "RpsTicket": format!("d={ms_access}")
            },
            "RelyingParty": "http://auth.xboxlive.com",
            "TokenType": "JWT"
        }))
        .send()
        .await
        .map_err(|e| format!("Xbox Live 认证失败：{e}"))?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    finish_chain(&xbl, refresh_token).await
}

async fn finish_chain(xbl: &serde_json::Value, refresh_token: &str) -> Result<Account, String> {
    let xbl_token = xbl["Token"].as_str().unwrap_or_default().to_string();
    if xbl_token.is_empty() {
        return Err("Xbox Live 认证未返回令牌".into());
    }
    let uhs = xbl["DisplayClaims"]["xui"][0]["uhs"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    // 2) XSTS
    let xsts_res = http()
        .post("https://xsts.auth.xboxlive.com/xsts/authorize")
        .json(&json!({
            "Properties": {
                "SandboxId": "RETAIL",
                "UserTokens": [xbl_token]
            },
            "RelyingParty": "rp://api.minecraftservices.com/",
            "TokenType": "JWT"
        }))
        .send()
        .await
        .map_err(|e| format!("XSTS 认证失败：{e}"))?;
    if xsts_res.status().as_u16() == 401 {
        let value: serde_json::Value = xsts_res.json().await.unwrap_or(json!({}));
        let xerr = value["XErr"].as_u64().unwrap_or(0);
        return Err(match xerr {
            2148916233 => "该微软账号还没有 Xbox 档案，请先在 Xbox 官网创建".into(),
            2148916235 => "该账号所在地区无法使用 Xbox 服务".into(),
            2148916238 => "未成年账号需要家长同意后才能登录".into(),
            _ => format!("XSTS 认证被拒绝（XErr {xerr}）"),
        });
    }
    let xsts: serde_json::Value = xsts_res.json().await.map_err(|e| e.to_string())?;
    let xsts_token = xsts["Token"].as_str().unwrap_or_default().to_string();
    if xsts_token.is_empty() {
        return Err("XSTS 认证未返回令牌".into());
    }

    // 3) Minecraft 登录
    let mc_res = http()
        .post("https://api.minecraftservices.com/authentication/login_with_xbox")
        .json(&json!({ "identityToken": format!("XBL3.0 x={uhs};{xsts_token}") }))
        .send()
        .await
        .map_err(|e| format!("Minecraft 登录失败：{e}"))?;
    if !mc_res.status().is_success() {
        return Err(format!(
            "Minecraft 登录失败（HTTP {}）",
            mc_res.status().as_u16()
        ));
    }
    let mc: serde_json::Value = mc_res.json().await.map_err(|e| e.to_string())?;
    let access = mc["access_token"].as_str().unwrap_or_default().to_string();
    let expires_in = mc["expires_in"].as_i64().unwrap_or(86400);

    // 4) 档案
    let profile_res = http()
        .get("https://api.minecraftservices.com/minecraft/profile")
        .bearer_auth(&access)
        .send()
        .await
        .map_err(|e| format!("获取档案失败：{e}"))?;
    if profile_res.status().as_u16() == 404 {
        return Err("该账号还没有购买 Minecraft Java 版".into());
    }
    let profile: serde_json::Value = profile_res.json().await.map_err(|e| e.to_string())?;
    let username = profile["name"].as_str().unwrap_or_default().to_string();
    let uuid = profile["id"].as_str().unwrap_or_default().to_string();
    if username.is_empty() {
        return Err("无法读取 Minecraft 档案".into());
    }

    Ok(Account {
        id: format!("ms-{uuid}"),
        username,
        uuid,
        kind: "microsoft".into(),
        access_token: Some(access),
        refresh_token: Some(refresh_token.to_string()),
        expires_at: Some(now_ms() + expires_in * 1000),
        live: Some(true),
        created_at: now_ms(),
    })
}

/// 内置登录窗（login.live.com）授权码换令牌，再走 XBL → XSTS → Minecraft 链路。
pub async fn complete_live_code(code: &str) -> Result<Account, String> {
    let body = format!(
        "client_id=00000000402b5328&redirect_uri=https%3A%2F%2Flogin.live.com%2Foauth20_desktop.srf&grant_type=authorization_code&code={}",
        urlencoding(code)
    );
    let res = http()
        .post("https://login.live.com/oauth20_token.srf")
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
        .map_err(|e| format!("请求令牌失败：{e}"))?;
    if !res.status().is_success() {
        let status = res.status().as_u16();
        let text = res.text().await.unwrap_or_default();
        return Err(format!("令牌交换失败（HTTP {status}）：{text}"));
    }
    let token: serde_json::Value = res.json().await.map_err(|e| e.to_string())?;
    let access = token["access_token"].as_str().unwrap_or_default().to_string();
    let refresh = token["refresh_token"].as_str().unwrap_or_default().to_string();
    if access.is_empty() {
        return Err("未获取到微软访问令牌".into());
    }
    live_login_chain(&access, &refresh).await
}

async fn live_login_chain(ms_access: &str, refresh_token: &str) -> Result<Account, String> {
    let xbl: serde_json::Value = http()
        .post("https://user.auth.xboxlive.com/user/authenticate")
        .json(&json!({
            "Properties": {
                "AuthMethod": "RPS",
                "SiteName": "user.auth.xboxlive.com",
                "RpsTicket": format!("t={ms_access}")
            },
            "RelyingParty": "http://auth.xboxlive.com",
            "TokenType": "JWT"
        }))
        .send()
        .await
        .map_err(|e| format!("Xbox Live 认证失败：{e}"))?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    finish_chain(&xbl, refresh_token).await
}

pub fn authorize_url(custom_client_id: &str) -> String {
    format!(
        "https://login.microsoftonline.com/consumers/oauth2/v2.0/authorize?client_id={}&response_type=code&redirect_uri=http%3A%2F%2Flocalhost%3A25566%2Fauth&scope={}&prompt=select_account",
        client_id(custom_client_id),
        SCOPE.replace(' ', "%20")
    )
}

fn urlencoding(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}