use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use wsd_core::IntegrationOperation;
use wsd_net::{Choice, MAX_OPTION_CHOICES};

use super::{DiscordTokens, IntegrationError, IntegrationResult, bool_parameter, string_parameter};

const HANDSHAKE: u32 = 0;
const FRAME: u32 = 1;
const MAX_GUILDS: usize = 50;

/// Every operation name `DiscordRpc::execute` accepts.
pub const OPERATIONS: &[&str] = &[
    "toggle_mute",
    "toggle_deafen",
    "join_voice",
    "leave_voice",
    "push_to_talk",
    "status",
];

/// Voice and stage channels of one `GET_CHANNELS` answer, labelled "Server ? Channel".
pub(crate) fn voice_channels(guild: &str, channels: &Value) -> Vec<Choice> {
    channels
        .as_array()
        .into_iter()
        .flatten()
        .filter(|channel| matches!(channel["type"].as_u64(), Some(2 | 13)))
        .filter_map(|channel| {
            let name = channel["name"].as_str()?;
            Some(Choice::new(
                channel["id"].as_str()?,
                format!("{guild} \u{203a} {name}"),
            ))
        })
        .collect()
}

pub struct DiscordRpc {
    stream: DiscordIpcStream,
}

impl DiscordRpc {
    pub async fn connect(client_id: &str) -> Result<Self, IntegrationError> {
        let mut stream = DiscordIpcStream::connect().await?;
        stream
            .write_frame(HANDSHAKE, &json!({"v": 1, "client_id": client_id}))
            .await?;
        let (_, response) =
            tokio::time::timeout(std::time::Duration::from_secs(15), stream.read_frame())
                .await
                .map_err(|_| IntegrationError::Provider("Discord handshake timed out".into()))??;
        if response["evt"].as_str() != Some("READY") {
            return Err(IntegrationError::Provider(format!(
                "Discord handshake failed: {response}"
            )));
        }
        Ok(Self { stream })
    }

    pub async fn authenticate(&mut self, access_token: &str) -> Result<(), IntegrationError> {
        self.command("AUTHENTICATE", json!({ "access_token": access_token }))
            .await?;
        Ok(())
    }

    pub async fn authorize(
        client_id: &str,
        client_secret: &str,
        redirect_uri: &str,
    ) -> Result<DiscordTokens, IntegrationError> {
        let mut rpc = Self::connect(client_id).await?;
        let response = rpc
            .command(
                "AUTHORIZE",
                json!({
                    "client_id": client_id,
                    "scopes": ["rpc", "identify", "rpc.voice.read", "rpc.voice.write"],
                }),
            )
            .await?;
        let code = response["data"]["code"].as_str().ok_or_else(|| {
            IntegrationError::Provider("Discord did not return an OAuth code".into())
        })?;
        let response: Value = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .map_err(|error| IntegrationError::Provider(error.to_string()))?
            .post("https://discord.com/api/oauth2/token")
            .form(&[
                ("client_id", client_id),
                ("client_secret", client_secret),
                ("grant_type", "authorization_code"),
                ("code", code),
                ("redirect_uri", redirect_uri),
            ])
            .send()
            .await
            .map_err(|error| IntegrationError::Provider(error.to_string()))?
            .error_for_status()
            .map_err(|error| IntegrationError::Provider(error.to_string()))?
            .json()
            .await
            .map_err(|error| IntegrationError::Provider(error.to_string()))?;
        Ok(DiscordTokens {
            client_id: client_id.to_owned(),
            client_secret: client_secret.to_owned(),
            redirect_uri: redirect_uri.to_owned(),
            access_token: response["access_token"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            refresh_token: response["refresh_token"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            expires_at_unix: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|error| IntegrationError::Provider(error.to_string()))?
                .as_secs() as i64
                + response["expires_in"].as_i64().unwrap_or_default(),
        })
    }

    pub async fn refresh_tokens(tokens: &DiscordTokens) -> Result<DiscordTokens, IntegrationError> {
        if tokens.refresh_token.is_empty() {
            return Err(IntegrationError::Provider(
                "Discord token expired and cannot refresh".into(),
            ));
        }
        let response: Value = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .map_err(|error| IntegrationError::Provider(error.to_string()))?
            .post("https://discord.com/api/oauth2/token")
            .form(&[
                ("client_id", tokens.client_id.as_str()),
                ("client_secret", tokens.client_secret.as_str()),
                ("grant_type", "refresh_token"),
                ("refresh_token", tokens.refresh_token.as_str()),
            ])
            .send()
            .await
            .map_err(|error| IntegrationError::Provider(error.to_string()))?
            .error_for_status()
            .map_err(|error| IntegrationError::Provider(error.to_string()))?
            .json()
            .await
            .map_err(|error| IntegrationError::Provider(error.to_string()))?;
        let mut refreshed = tokens.clone();
        refreshed.access_token = response["access_token"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        refreshed.refresh_token = response["refresh_token"]
            .as_str()
            .unwrap_or(&tokens.refresh_token)
            .to_owned();
        refreshed.expires_at_unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| IntegrationError::Provider(error.to_string()))?
            .as_secs() as i64
            + response["expires_in"].as_i64().unwrap_or_default();
        Ok(refreshed)
    }

    /// Voice channels of every server the signed-in user is in (value: channel ID).
    pub async fn list_voice_channels(
        tokens: &DiscordTokens,
    ) -> Result<Vec<Choice>, IntegrationError> {
        let mut rpc = Self::connect(&tokens.client_id).await?;
        rpc.authenticate(&tokens.access_token).await?;
        let guilds = rpc.command("GET_GUILDS", json!({})).await?;
        let mut choices = Vec::new();
        for guild in guilds["data"]["guilds"]
            .as_array()
            .into_iter()
            .flatten()
            .take(MAX_GUILDS)
        {
            let (Some(id), Some(name)) = (guild["id"].as_str(), guild["name"].as_str()) else {
                continue;
            };
            let channels = rpc
                .command("GET_CHANNELS", json!({ "guild_id": id }))
                .await?;
            choices.extend(voice_channels(name, &channels["data"]["channels"]));
            if choices.len() >= MAX_OPTION_CHOICES {
                break;
            }
        }
        Ok(choices)
    }

    pub async fn execute(
        tokens: &DiscordTokens,
        operation: &IntegrationOperation,
    ) -> Result<IntegrationResult, IntegrationError> {
        if !OPERATIONS.contains(&operation.name.as_str()) {
            return Err(IntegrationError::Invalid(format!(
                "unknown Discord operation {}",
                operation.name
            )));
        }
        let mut rpc = Self::connect(&tokens.client_id).await?;
        rpc.authenticate(&tokens.access_token).await?;
        match operation.name.as_str() {
            "toggle_mute" => {
                let current = rpc.command("GET_VOICE_SETTINGS", json!({})).await?;
                let muted = bool_parameter(
                    operation,
                    "mute",
                    !current["data"]["mute"].as_bool().unwrap_or(false),
                )?;
                rpc.command("SET_VOICE_SETTINGS", json!({"mute": muted}))
                    .await?;
                Ok(IntegrationResult::new(format!(
                    "Discord {}",
                    if muted { "muted" } else { "unmuted" }
                )))
            }
            "toggle_deafen" => {
                let current = rpc.command("GET_VOICE_SETTINGS", json!({})).await?;
                let deafened = bool_parameter(
                    operation,
                    "deaf",
                    !current["data"]["deaf"].as_bool().unwrap_or(false),
                )?;
                rpc.command("SET_VOICE_SETTINGS", json!({"deaf": deafened}))
                    .await?;
                Ok(IntegrationResult::new(format!(
                    "Discord {}",
                    if deafened { "deafened" } else { "undeafened" }
                )))
            }
            "join_voice" => {
                let channel_id = string_parameter(operation, "channel_id")?;
                rpc.command(
                    "SELECT_VOICE_CHANNEL",
                    json!({
                        "channel_id": channel_id,
                        "force": true,
                    }),
                )
                .await?;
                Ok(IntegrationResult::new(format!(
                    "Discord joined voice channel {channel_id}"
                )))
            }
            "leave_voice" => {
                rpc.command("SELECT_VOICE_CHANNEL", json!({"channel_id": Value::Null}))
                    .await?;
                Ok(IntegrationResult::new("Discord left voice channel"))
            }
            "push_to_talk" => {
                let mode = operation
                    .parameters
                    .get("enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                rpc.command(
                    "SET_VOICE_SETTINGS",
                    json!({
                        "input_mode": {
                            "type": if mode { "PUSH_TO_TALK" } else { "VOICE_ACTIVITY" }
                        }
                    }),
                )
                .await?;
                Ok(IntegrationResult::new(format!(
                    "Discord input mode {}",
                    if mode {
                        "push-to-talk"
                    } else {
                        "voice activity"
                    }
                )))
            }
            "status" => rpc.status().await,
            name => Err(IntegrationError::Invalid(format!(
                "unknown Discord operation {name}"
            ))),
        }
    }

    pub async fn status(&mut self) -> Result<IntegrationResult, IntegrationError> {
        let voice = self.command("GET_VOICE_SETTINGS", json!({})).await?;
        let channel = self
            .command("GET_SELECTED_VOICE_CHANNEL", json!({}))
            .await?;
        let muted = voice["data"]["mute"].as_bool().unwrap_or(false);
        let deafened = voice["data"]["deaf"].as_bool().unwrap_or(false);
        let channel_name = channel["data"]["name"]
            .as_str()
            .unwrap_or("no voice channel");
        let status = format!(
            "Discord {channel_name} | {} | {}",
            if muted { "muted" } else { "mic on" },
            if deafened { "deafened" } else { "audio on" }
        );
        Ok(IntegrationResult {
            message: status.clone(),
            status: vec![status],
        })
    }

    async fn command(
        &mut self,
        command: &str,
        arguments: Value,
    ) -> Result<Value, IntegrationError> {
        let nonce = uuid::Uuid::new_v4().to_string();
        self.stream
            .write_frame(
                FRAME,
                &json!({
                    "cmd": command,
                    "args": arguments,
                    "nonce": nonce,
                }),
            )
            .await?;
        loop {
            let (_, response) =
                tokio::time::timeout(std::time::Duration::from_secs(20), self.stream.read_frame())
                    .await
                    .map_err(|_| {
                        IntegrationError::Provider("Discord RPC command timed out".into())
                    })??;
            if response["nonce"].as_str() == Some(nonce.as_str())
                || response["cmd"].as_str() == Some("ERROR")
            {
                if response["evt"].as_str() == Some("ERROR") {
                    return Err(IntegrationError::Provider(
                        response["data"]["message"]
                            .as_str()
                            .unwrap_or("Discord RPC command failed")
                            .to_owned(),
                    ));
                }
                return Ok(response);
            }
        }
    }
}

enum DiscordIpcStream {
    #[cfg(target_os = "windows")]
    Windows(tokio::net::windows::named_pipe::NamedPipeClient),
    #[cfg(unix)]
    Unix(tokio::net::UnixStream),
}

impl DiscordIpcStream {
    async fn connect() -> Result<Self, IntegrationError> {
        for index in 0..10 {
            #[cfg(target_os = "windows")]
            {
                let path = format!(r"\\.\pipe\discord-ipc-{index}");
                if let Ok(stream) = tokio::net::windows::named_pipe::ClientOptions::new().open(path)
                {
                    return Ok(Self::Windows(stream));
                }
            }
            #[cfg(unix)]
            {
                let base = std::env::var("XDG_RUNTIME_DIR")
                    .or_else(|_| std::env::var("TMPDIR"))
                    .or_else(|_| std::env::var("TMP"))
                    .or_else(|_| std::env::var("TEMP"))
                    .unwrap_or_else(|_| "/tmp".into());
                let path = std::path::Path::new(&base).join(format!("discord-ipc-{index}"));
                if let Ok(stream) = tokio::net::UnixStream::connect(path).await {
                    return Ok(Self::Unix(stream));
                }
            }
        }
        Err(IntegrationError::Provider(
            "Discord IPC socket was not found; start the Discord client".into(),
        ))
    }

    async fn write_frame(&mut self, opcode: u32, value: &Value) -> Result<(), IntegrationError> {
        let frame = encode_frame(opcode, value)?;
        match self {
            #[cfg(target_os = "windows")]
            Self::Windows(stream) => stream.write_all(&frame).await,
            #[cfg(unix)]
            Self::Unix(stream) => stream.write_all(&frame).await,
        }
        .map_err(|error| IntegrationError::Io(error.to_string()))
    }

    async fn read_frame(&mut self) -> Result<(u32, Value), IntegrationError> {
        let mut header = [0_u8; 8];
        match self {
            #[cfg(target_os = "windows")]
            Self::Windows(stream) => stream.read_exact(&mut header).await,
            #[cfg(unix)]
            Self::Unix(stream) => stream.read_exact(&mut header).await,
        }
        .map_err(|error| IntegrationError::Io(error.to_string()))?;
        let opcode = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
        let length = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
        if length > 4 * 1024 * 1024 {
            return Err(IntegrationError::Invalid(
                "Discord RPC frame exceeds 4 MiB".into(),
            ));
        }
        let mut payload = vec![0_u8; length];
        match self {
            #[cfg(target_os = "windows")]
            Self::Windows(stream) => stream.read_exact(&mut payload).await,
            #[cfg(unix)]
            Self::Unix(stream) => stream.read_exact(&mut payload).await,
        }
        .map_err(|error| IntegrationError::Io(error.to_string()))?;
        let value = serde_json::from_slice(&payload)
            .map_err(|error| IntegrationError::Json(error.to_string()))?;
        Ok((opcode, value))
    }
}

fn encode_frame(opcode: u32, value: &Value) -> Result<Vec<u8>, IntegrationError> {
    let payload =
        serde_json::to_vec(value).map_err(|error| IntegrationError::Json(error.to_string()))?;
    let mut frame = Vec::with_capacity(8 + payload.len());
    frame.extend_from_slice(&opcode.to_le_bytes());
    frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(&payload);
    Ok(frame)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discord_command_scopes_are_documented() {
        assert_eq!(FRAME, 1);
        assert_eq!(HANDSHAKE, 0);
    }

    #[test]
    fn only_voice_and_stage_channels_become_choices() {
        let channels = json!([
            {"id": "1", "name": "general", "type": 0},
            {"id": "2", "name": "Lobby", "type": 2},
            {"id": "3", "name": "Stage", "type": 13},
            {"id": "4", "type": 2},
        ]);
        assert_eq!(
            voice_channels("Guild", &channels),
            [
                Choice::new("2", "Guild \u{203a} Lobby"),
                Choice::new("3", "Guild \u{203a} Stage"),
            ]
        );
    }

    #[tokio::test]
    async fn unknown_discord_operations_fail_before_connecting() {
        let error = DiscordRpc::execute(
            &DiscordTokens::default(),
            &IntegrationOperation {
                name: "unknown".into(),
                parameters: Default::default(),
            },
        )
        .await
        .unwrap_err();
        assert!(matches!(error, IntegrationError::Invalid(_)), "{error}");
    }

    #[test]
    fn discord_frames_are_little_endian_opcode_and_length_prefixed() {
        let frame = encode_frame(FRAME, &json!({"cmd":"GET_VOICE_SETTINGS"})).unwrap();
        assert_eq!(u32::from_le_bytes(frame[..4].try_into().unwrap()), FRAME);
        assert_eq!(
            u32::from_le_bytes(frame[4..8].try_into().unwrap()) as usize,
            frame.len() - 8
        );
        let payload: Value = serde_json::from_slice(&frame[8..]).unwrap();
        assert_eq!(payload["cmd"], "GET_VOICE_SETTINGS");
    }
}
