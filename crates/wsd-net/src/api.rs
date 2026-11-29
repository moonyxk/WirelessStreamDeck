use std::time::Duration;

use reqwest::Client;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::pairing::{
    DeletePairRequest, PairingRequest, PairingResolveResponse, RoomCreateRequest,
};
use crate::{DeviceIdentity, NetError, NetResult};

#[derive(Clone, Debug)]
pub struct ApiClient {
    base: Url,
    client: Client,
}

impl ApiClient {
    pub fn new(base: impl AsRef<str>) -> NetResult<Self> {
        let base = Url::parse(base.as_ref())?;
        if !base.path().ends_with('/') {
            return Err(NetError::invalid("API base URL must end with '/'"));
        }
        let client = Client::builder()
            .timeout(Duration::from_secs(20))
            .connect_timeout(Duration::from_secs(10))
            .user_agent("wireless-stream-deck/0.1.0")
            .build()?;
        Ok(Self { base, client })
    }

    pub async fn create_room(&self, request: &RoomCreateRequest) -> NetResult<uuid::Uuid> {
        let response: CreateRoomResponse = self
            .send_json(
                self.endpoint("api/rooms")?,
                self.client.post(self.endpoint("api/rooms")?).json(request),
            )
            .await?;
        uuid::Uuid::parse_str(&response.room_id)
            .map_err(|_| NetError::invalid("API returned an invalid room UUID"))
    }

    pub async fn create_pair(&self, request: &PairingRequest) -> NetResult<PairCreateResponse> {
        self.send_json(
            self.endpoint("api/pair")?,
            self.client.post(self.endpoint("api/pair")?).json(request),
        )
        .await
    }

    pub async fn resolve_pair(&self, code_hash: &str) -> NetResult<PairingResolveResponse> {
        let mut endpoint = self.endpoint("api/pair")?;
        endpoint
            .query_pairs_mut()
            .append_pair("code_hash", code_hash);
        self.send_json(endpoint.clone(), self.client.get(endpoint))
            .await
    }

    pub async fn revoke_pair(
        &self,
        identity: &DeviceIdentity,
        room_id: uuid::Uuid,
        code_hash: impl Into<String>,
    ) -> NetResult<()> {
        let request = DeletePairRequest::new(identity, room_id, code_hash);
        let endpoint = self.endpoint("api/pair")?;
        self.send_empty(
            endpoint.clone(),
            self.client.delete(endpoint).json(&request),
        )
        .await
    }

    pub async fn store_config(
        &self,
        identity: &DeviceIdentity,
        request: &StoreConfigRequest,
    ) -> NetResult<u64> {
        let signed = SignedStoreConfig {
            room_id: &request.room_id,
            revision: request.revision,
            nonce: &request.nonce,
            ciphertext: &request.ciphertext,
            signature: identity.signature_base64(request.signature_message().as_bytes()),
        };
        let response: StoreConfigResponse = self
            .send_json(
                self.endpoint("api/config")?,
                self.client.put(self.endpoint("api/config")?).json(&signed),
            )
            .await?;
        Ok(response.revision)
    }

    fn endpoint(&self, path: &str) -> NetResult<Url> {
        self.base.join(path).map_err(NetError::from)
    }

    async fn send_json<T: for<'a> Deserialize<'a>>(
        &self,
        endpoint: Url,
        request: reqwest::RequestBuilder,
    ) -> NetResult<T> {
        let response = request.send().await?;
        let status = response.status();
        if !status.is_success() {
            let message = response
                .text()
                .await
                .unwrap_or_else(|_| format!("request to {} failed", endpoint));
            return Err(NetError::Api {
                status: status.as_u16(),
                message,
            });
        }
        response.json().await.map_err(NetError::from)
    }

    async fn send_empty(&self, endpoint: Url, request: reqwest::RequestBuilder) -> NetResult<()> {
        let response = request.send().await?;
        if response.status().is_success() {
            Ok(())
        } else {
            let status = response.status();
            let message = response
                .text()
                .await
                .unwrap_or_else(|_| format!("request to {} failed", endpoint));
            Err(NetError::Api {
                status: status.as_u16(),
                message,
            })
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct StoreConfigRequest {
    pub room_id: String,
    pub revision: u64,
    pub nonce: String,
    pub ciphertext: String,
}

impl StoreConfigRequest {
    #[must_use]
    pub fn signature_message(&self) -> String {
        format!(
            "{}|{}|{}|{}",
            self.room_id, self.revision, self.nonce, self.ciphertext
        )
    }
}

#[derive(Serialize)]
struct SignedStoreConfig<'a> {
    room_id: &'a str,
    revision: u64,
    nonce: &'a str,
    ciphertext: &'a str,
    signature: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct PairCreateResponse {
    pub code_hash: String,
    pub expires_at: String,
}

#[derive(Deserialize)]
struct CreateRoomResponse {
    room_id: String,
}

#[derive(Deserialize)]
struct StoreConfigResponse {
    revision: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_signing_message_matches_the_vercel_contract() {
        let request = StoreConfigRequest {
            room_id: "room".into(),
            revision: 7,
            nonce: "nonce".into(),
            ciphertext: "ciphertext".into(),
        };
        assert_eq!(request.signature_message(), "room|7|nonce|ciphertext");
    }

    #[test]
    fn api_base_requires_a_directory_url() {
        assert!(ApiClient::new("https://example.test/api").is_err());
        assert!(ApiClient::new("https://example.test/api/").is_ok());
    }
}
