//! Built-in and custom upload provider implementations.

use std::str::FromStr;

use anyhow::{Result, bail};
use reqwest::{Url, header::HeaderMap, multipart};
use serde::{Deserialize, Serialize};

use super::{UploadPayload, UploadReceipt, UploadTarget, address_without_secrets};

mod catbox;
mod custom;
mod img_fish;
mod imgur;
mod litterbox;
mod pixeldrain;
mod sul;

pub(super) struct ResponseMetadata {
    pub filename: String,
    pub size_bytes: u64,
}

/// Behavior required from an upload provider.
pub(super) trait Provider {
    const NAME: &'static str;
    const FIELD: &'static str;
    const NEEDS_CREDENTIAL: bool = false;
    const IMAGES_ONLY: bool = false;
    const SUPPORTS_LIFETIME: bool = false;

    fn endpoint(target: &UploadTarget, lifetime_seconds: u32) -> Result<Url>;

    fn headers(_target: &UploadTarget) -> Result<HeaderMap> {
        Ok(HeaderMap::new())
    }

    fn form(part: multipart::Part, _target: &UploadTarget) -> multipart::Form {
        multipart::Form::new().part(Self::FIELD, part)
    }

    fn parse(
        body: &[u8],
        target: &UploadTarget,
        metadata: ResponseMetadata,
    ) -> Result<UploadReceipt>;
}

/// Upload service selected for desktop and headless transfers.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UploaderKind {
    #[default]
    Custom,
    ImgFish,
    Catbox,
    Litterbox,
    Pixeldrain,
    Imgur,
    Vgy,
    Uguu,
    TransferSh,
    Sul,
}

impl UploaderKind {
    /// Providers offered for new configurations, in the desktop selector order.
    pub const AVAILABLE: [Self; 7] = [
        Self::Custom,
        Self::ImgFish,
        Self::Catbox,
        Self::Litterbox,
        Self::Imgur,
        Self::Pixeldrain,
        Self::Sul,
    ];

    /// Return whether the provider is available for new uploads.
    #[must_use]
    pub const fn is_available(self) -> bool {
        self.retirement_message().is_none()
    }

    /// Explain why a saved legacy destination needs a new explicit selection.
    #[must_use]
    pub const fn retirement_message(self) -> Option<&'static str> {
        match self {
            Self::Vgy => Some(
                "vgy.me is no longer offered because its upload API could not be verified. Choose \
                 another host.",
            ),

            Self::Uguu => Some("Uguu was shut down by its operator. Choose another host."),

            Self::TransferSh => Some(
                "The public transfer.sh service is unavailable. Choose another host, or configure \
                 your own server.",
            ),

            _ => None,
        }
    }

    /// Return the provider name shown to users.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Custom => custom::Custom::NAME,
            Self::ImgFish => img_fish::ImgFish::NAME,
            Self::Catbox => catbox::Catbox::NAME,
            Self::Litterbox => litterbox::Litterbox::NAME,
            Self::Pixeldrain => pixeldrain::Pixeldrain::NAME,
            Self::Imgur => imgur::Imgur::NAME,
            Self::Vgy => "vgy.me",
            Self::Uguu => "Uguu",
            Self::TransferSh => "transfer.sh",
            Self::Sul => sul::Sul::NAME,
        }
    }

    /// Return whether the provider requires a credential value.
    #[must_use]
    pub const fn requires_credential(self) -> bool {
        match self {
            Self::Custom => custom::Custom::NEEDS_CREDENTIAL,
            Self::ImgFish => img_fish::ImgFish::NEEDS_CREDENTIAL,
            Self::Catbox => catbox::Catbox::NEEDS_CREDENTIAL,
            Self::Litterbox => litterbox::Litterbox::NEEDS_CREDENTIAL,
            Self::Pixeldrain => pixeldrain::Pixeldrain::NEEDS_CREDENTIAL,
            Self::Imgur => imgur::Imgur::NEEDS_CREDENTIAL,
            Self::Vgy | Self::Uguu | Self::TransferSh => false,
            Self::Sul => sul::Sul::NEEDS_CREDENTIAL,
        }
    }

    /// Return whether the provider implements `ShareR`'s lifetime query.
    #[must_use]
    pub const fn supports_lifetime(self) -> bool {
        match self {
            Self::Custom => custom::Custom::SUPPORTS_LIFETIME,
            Self::ImgFish => img_fish::ImgFish::SUPPORTS_LIFETIME,
            Self::Catbox => catbox::Catbox::SUPPORTS_LIFETIME,
            Self::Litterbox => litterbox::Litterbox::SUPPORTS_LIFETIME,
            Self::Pixeldrain => pixeldrain::Pixeldrain::SUPPORTS_LIFETIME,
            Self::Imgur => imgur::Imgur::SUPPORTS_LIFETIME,
            Self::Vgy | Self::Uguu | Self::TransferSh => false,
            Self::Sul => sul::Sul::SUPPORTS_LIFETIME,
        }
    }

    /// Whether the host gets a neutral name.
    ///
    /// It would show the real one to everybody with the link.
    #[must_use]
    pub const fn hides_names(self) -> bool {
        matches!(self, Self::ImgFish)
    }

    /// Refuse a file that the host never takes, before anything of it is sent.
    ///
    /// # Errors
    ///
    /// Returns an error that says what the host takes instead.
    pub fn validate_payload(self, payload: &UploadPayload) -> Result<()> {
        let mime = payload.mime.as_str();

        anyhow::ensure!(
            !self.images_only() || mime.starts_with("image/"),
            "{} only accepts images",
            self.name()
        );

        if self == Self::Imgur {
            anyhow::ensure!(
                matches!(
                    mime,
                    "image/jpeg"
                        | "image/jpg"
                        | "image/png"
                        | "image/gif"
                        | "image/apng"
                        | "image/tiff"
                ),
                "Imgur accepts JPEG, PNG, GIF, APNG, and TIFF images; choose another host for \
                 this file format"
            );
        }

        if self == Self::ImgFish {
            return img_fish::validate(payload);
        }

        // The other size limits depend on a plan or are ambiguous, so the host decides about them.
        Ok(())
    }

    pub(super) const fn images_only(self) -> bool {
        match self {
            Self::Custom => custom::Custom::IMAGES_ONLY,
            Self::ImgFish => img_fish::ImgFish::IMAGES_ONLY,
            Self::Catbox => catbox::Catbox::IMAGES_ONLY,
            Self::Litterbox => litterbox::Litterbox::IMAGES_ONLY,
            Self::Pixeldrain => pixeldrain::Pixeldrain::IMAGES_ONLY,
            Self::Imgur => imgur::Imgur::IMAGES_ONLY,
            Self::Vgy | Self::Uguu | Self::TransferSh => false,
            Self::Sul => sul::Sul::IMAGES_ONLY,
        }
    }

    /// The name of a file as the host gets it. The history keeps the real one.
    pub(super) fn name_for_host(self, filename: String) -> String {
        if self.hides_names() {
            img_fish::neutral_name(&filename)
        } else {
            filename
        }
    }

    pub(super) fn endpoint(self, target: &UploadTarget, lifetime_seconds: u32) -> Result<Url> {
        match self {
            Self::Custom => custom::Custom::endpoint(target, lifetime_seconds),

            Self::ImgFish => img_fish::ImgFish::endpoint(target, lifetime_seconds),

            Self::Catbox => catbox::Catbox::endpoint(target, lifetime_seconds),

            Self::Litterbox => litterbox::Litterbox::endpoint(target, lifetime_seconds),

            Self::Pixeldrain => pixeldrain::Pixeldrain::endpoint(target, lifetime_seconds),

            Self::Imgur => imgur::Imgur::endpoint(target, lifetime_seconds),

            Self::Vgy | Self::Uguu | Self::TransferSh => {
                bail!("{} takes no more uploads", self.name())
            }

            Self::Sul => sul::Sul::endpoint(target, lifetime_seconds),
        }
    }

    pub(super) fn headers(self, target: &UploadTarget) -> Result<HeaderMap> {
        match self {
            Self::Custom => custom::Custom::headers(target),
            Self::ImgFish => img_fish::ImgFish::headers(target),
            Self::Catbox => catbox::Catbox::headers(target),
            Self::Litterbox => litterbox::Litterbox::headers(target),
            Self::Pixeldrain => pixeldrain::Pixeldrain::headers(target),
            Self::Imgur => imgur::Imgur::headers(target),
            Self::Vgy | Self::Uguu | Self::TransferSh => Ok(HeaderMap::new()),
            Self::Sul => sul::Sul::headers(target),
        }
    }

    pub(super) fn form(self, part: multipart::Part, target: &UploadTarget) -> multipart::Form {
        match self {
            Self::Custom => custom::Custom::form(part, target),
            Self::ImgFish => img_fish::ImgFish::form(part, target),
            Self::Catbox => catbox::Catbox::form(part, target),
            Self::Litterbox => litterbox::Litterbox::form(part, target),
            Self::Pixeldrain => pixeldrain::Pixeldrain::form(part, target),
            Self::Imgur => imgur::Imgur::form(part, target),
            Self::Vgy | Self::Uguu | Self::TransferSh => multipart::Form::new().part("file", part),
            Self::Sul => sul::Sul::form(part, target),
        }
    }

    pub(super) fn parse(
        self,
        body: &[u8],
        target: &UploadTarget,
        metadata: ResponseMetadata,
    ) -> Result<UploadReceipt> {
        match self {
            Self::Custom => custom::Custom::parse(body, target, metadata),

            Self::ImgFish => img_fish::ImgFish::parse(body, target, metadata),

            Self::Catbox => catbox::Catbox::parse(body, target, metadata),

            Self::Litterbox => litterbox::Litterbox::parse(body, target, metadata),

            Self::Pixeldrain => pixeldrain::Pixeldrain::parse(body, target, metadata),

            Self::Imgur => imgur::Imgur::parse(body, target, metadata),

            Self::Vgy | Self::Uguu | Self::TransferSh => {
                bail!("{} takes no more uploads", self.name())
            }

            Self::Sul => sul::Sul::parse(body, target, metadata),
        }
    }
}

impl FromStr for UploaderKind {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self> {
        let normalized = value.trim().to_ascii_lowercase();

        match normalized.as_str() {
            "custom" => Ok(Self::Custom),
            "img.fish" | "imgfish" | "img-fish" => Ok(Self::ImgFish),
            "imgur" => Ok(Self::Imgur),
            "catbox" | "catbox.moe" => Ok(Self::Catbox),
            "litterbox" | "litterbox.catbox.moe" => Ok(Self::Litterbox),
            "pixeldrain" | "pixeldrain.com" => Ok(Self::Pixeldrain),
            "vgy" | "vgy.me" => Ok(Self::Vgy),
            "uguu" => Ok(Self::Uguu),
            "transfer" | "transfer.sh" | "transfer-sh" => Ok(Self::TransferSh),
            "s-ul" | "sul" | "s-ul.eu" => Ok(Self::Sul),
            // It can be an address that lacks its beginning.
            _ => bail!("unknown uploader '{}'", address_without_secrets(value)),
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub(in crate::upload) fn form_body(form: multipart::Form) -> String {
        use futures_util::StreamExt;

        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let body = runtime.block_on(async {
            let stream = form.into_stream();

            futures_util::pin_mut!(stream);
            let mut body = Vec::new();

            while let Some(chunk) = stream.next().await {
                body.extend_from_slice(&chunk.unwrap());
            }

            body
        });

        String::from_utf8(body).unwrap()
    }

    #[test]
    fn retired_hosts_are_not_offered_for_new_uploads() {
        assert!(
            UploaderKind::AVAILABLE
                .into_iter()
                .all(UploaderKind::is_available)
        );

        for kind in [
            UploaderKind::Vgy,
            UploaderKind::Uguu,
            UploaderKind::TransferSh,
        ] {
            assert!(!kind.is_available());
            assert!(!UploaderKind::AVAILABLE.contains(&kind));
        }
    }

    #[test]
    fn saved_provider_names_round_trip_without_migration() {
        for kind in UploaderKind::AVAILABLE.into_iter().chain([
            UploaderKind::Vgy,
            UploaderKind::Uguu,
            UploaderKind::TransferSh,
        ]) {
            let encoded = serde_json::to_string(&kind).unwrap();

            assert_eq!(
                serde_json::from_str::<UploaderKind>(&encoded).unwrap(),
                kind
            );
        }

        assert_eq!(
            serde_json::from_str::<UploaderKind>("\"img_fish\"").unwrap(),
            UploaderKind::ImgFish
        );
        assert_eq!(
            serde_json::from_str::<UploaderKind>("\"vgy\"").unwrap(),
            UploaderKind::Vgy
        );
        assert_eq!(
            serde_json::from_str::<UploaderKind>("\"uguu\"").unwrap(),
            UploaderKind::Uguu
        );
        assert_eq!(
            serde_json::from_str::<UploaderKind>("\"transfer_sh\"").unwrap(),
            UploaderKind::TransferSh
        );
    }

    #[test]
    fn imgur_rejects_undocumented_formats_before_upload() {
        let validate = |mime: &str| {
            UploaderKind::Imgur.validate_payload(&UploadPayload::from_bytes(
                Vec::new(),
                "capture".to_owned(),
                mime.to_owned(),
            ))
        };

        for mime in [
            "image/jpeg",
            "image/jpg",
            "image/png",
            "image/gif",
            "image/apng",
            "image/tiff",
        ] {
            assert!(validate(mime).is_ok(), "{mime}");
        }

        for mime in [
            "image/webp",
            "image/svg+xml",
            "image/avif",
            "image/bmp",
            "video/mp4",
            "application/octet-stream",
        ] {
            assert!(validate(mime).is_err(), "{mime}");
        }
    }

    #[test]
    fn cli_names_accept_common_spellings() {
        assert_eq!("vgy.me".parse::<UploaderKind>().unwrap(), UploaderKind::Vgy);
        assert_eq!("uguu".parse::<UploaderKind>().unwrap(), UploaderKind::Uguu);
        assert_eq!(
            "transfer-sh".parse::<UploaderKind>().unwrap(),
            UploaderKind::TransferSh
        );
        assert_eq!("sul".parse::<UploaderKind>().unwrap(), UploaderKind::Sul);

        for name in ["img.fish", "IMGFISH", "img-fish"] {
            assert_eq!(name.parse::<UploaderKind>().unwrap(), UploaderKind::ImgFish);
        }

        assert_eq!(
            "catbox.moe".parse::<UploaderKind>().unwrap(),
            UploaderKind::Catbox
        );
        assert_eq!(
            "litterbox".parse::<UploaderKind>().unwrap(),
            UploaderKind::Litterbox
        );
        assert_eq!(
            "pixeldrain.com".parse::<UploaderKind>().unwrap(),
            UploaderKind::Pixeldrain
        );
    }
}
