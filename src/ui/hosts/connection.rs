//! What a host has to be told before its first upload, and what is missing.

use gpui_kit::SharedString;
use sharer::{
    config::{AppConfig, ProviderCredentials},
    upload::{
        LitterboxRetention, UploadTarget, UploaderKind, address_without_secrets,
        canonical_uploader_endpoint, validate_upload_header,
    },
};

use super::LinkTime;
use crate::{app::desktop::Desktop, ui::words};

const ADDRESS_HELP: &str =
    "ShareR sends the file in the form field \"file\" and reads the link from a JSON answer.";
/// The controller does so, because a header can be a key for one server only.
pub(super) const ADDRESS_WITH_HEADER_HELP: &str = "ShareR sends the file in the form field \"file\" and \
                                        reads the link from a JSON answer. Changing the address \
                                        clears the header.";
const ADDRESS_EXAMPLE: &str = "https://uploads.example/upload";
/// What nearly every server calls the header with the key.
///
/// It stands in the field as if it had been typed, and is stored as soon as there is a key.
pub(super) const USUAL_HEADER: &str = "Authorization";

/// The two places where a host is configured. Each has its own draft.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum HostDraft {
    Settings,
    Setup,
}

/// A value that is typed. The address and the header belong to the own server.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum HostField {
    Address,
    HeaderName,
    HeaderValue,
    ImgurKey,
    PixeldrainKey,
    SulKey,
}

/// Everything that hosts were told in one of the drafts.
///
/// It holds credentials, so its debug output is redacted.
#[derive(Clone, Copy)]
pub(crate) struct Connection<'a> {
    /// Nothing while the setup keeps captures on this computer.
    pub kind: Option<UploaderKind>,
    /// What the own server is asked for.
    pub lifetime_seconds: u32,
    pub litterbox: LitterboxRetention,
    address: &'a str,
    header_name: &'a str,
    header_value: &'a str,
    header_endpoint: &'a str,
    credentials: &'a ProviderCredentials,
}

/// The first thing that keeps a host from being used, worded as the next step.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Problem {
    /// Where it is solved. Nothing when only another host solves it.
    pub field: Option<HostField>,
    pub words: SharedString,
}

impl HostDraft {
    /// Read the draft.
    pub(crate) fn connection(self, desktop: &Desktop) -> Connection<'_> {
        match self {
            Self::Settings => Connection::of(&desktop.state.settings.draft),

            Self::Setup => {
                let wizard = &desktop.state.wizard;

                Connection {
                    kind: wizard.provider,
                    ..Connection::of(&wizard.draft)
                }
            }
        }
    }

    /// Take over what was typed into a field.
    ///
    /// The controller drops the header when the address changes, see there.
    pub(super) fn store(self, field: HostField, value: String, desktop: &mut Desktop) {
        match field {
            HostField::Address => match self {
                Self::Settings => desktop.edit_custom_endpoint(value),
                Self::Setup => desktop.edit_wizard_endpoint(value),
            },

            HostField::HeaderName => {
                self.edit_header(desktop, |draft| set_header_name(draft, value));
            }

            HostField::HeaderValue => {
                self.edit_header(desktop, |draft| set_header_value(draft, value));
            }

            HostField::ImgurKey => {
                self.edit(desktop, |draft| draft.uploader_credentials.imgur = value);
            }

            HostField::PixeldrainKey => {
                self.edit(desktop, |draft| {
                    draft.uploader_credentials.pixeldrain = value;
                });
            }

            HostField::SulKey => {
                self.edit(desktop, |draft| draft.uploader_credentials.sul = value);
            }
        }
    }

    pub(super) fn store_lifetime(self, seconds: u32, desktop: &mut Desktop) {
        self.edit(desktop, |draft| draft.lifetime_seconds = seconds);
    }

    pub(super) fn store_litterbox(self, time: LitterboxRetention, desktop: &mut Desktop) {
        self.edit(desktop, |draft| draft.litterbox_retention = time);
    }

    fn edit(self, desktop: &mut Desktop, edit: impl FnOnce(&mut AppConfig)) {
        match self {
            Self::Settings => desktop.edit_settings(edit),
            Self::Setup => desktop.edit_wizard(|wizard| edit(&mut wizard.draft)),
        }
    }

    fn edit_header(self, desktop: &mut Desktop, edit: impl FnOnce(&mut AppConfig)) {
        match self {
            Self::Settings => desktop.edit_custom_header(edit),
            Self::Setup => desktop.edit_wizard_header(edit),
        }
    }
}

impl HostField {
    pub(crate) const ALL: [Self; 6] = [
        Self::Address,
        Self::HeaderName,
        Self::HeaderValue,
        Self::ImgurKey,
        Self::PixeldrainKey,
        Self::SulKey,
    ];

    /// What the two halves of the header are for. It stands above both.
    pub(crate) const HEADER: &'static str = "Key or token (header)";

    /// The key that a host asks for.
    pub(crate) const fn key_of(kind: UploaderKind) -> Option<Self> {
        match kind {
            UploaderKind::Imgur => Some(Self::ImgurKey),
            UploaderKind::Pixeldrain => Some(Self::PixeldrainKey),
            UploaderKind::Sul => Some(Self::SulKey),
            _ => None,
        }
    }

    /// Element id of the input.
    pub(crate) const fn id(self) -> &'static str {
        match self {
            Self::Address => "server-address",
            Self::HeaderName => "header-name",
            Self::HeaderValue => "header-value",
            Self::ImgurKey => "imgur-key",
            Self::PixeldrainKey => "pixeldrain-key",
            Self::SulKey => "sul-key",
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Address => "Server address",
            Self::HeaderName => "Header name",
            Self::HeaderValue => "Header value",
            Self::ImgurKey => "Imgur client ID",
            Self::PixeldrainKey => "Pixeldrain API key",
            Self::SulKey => "s-ul account key",
        }
    }

    pub(super) const fn placeholder(self) -> &'static str {
        match self {
            Self::Address => ADDRESS_EXAMPLE,
            Self::HeaderName => USUAL_HEADER,
            Self::HeaderValue => "Key or token",
            Self::ImgurKey | Self::PixeldrainKey | Self::SulKey => "Required",
        }
    }

    /// Who gets the value, or what it is for.
    pub(super) fn help(self, connection: &Connection<'_>) -> SharedString {
        let stored = |source: &str, host: &str| {
            let computer = words::COMPUTER;

            format!("{source} Stored on this {computer} and sent only to {host}.").into()
        };

        match self {
            Self::Address if connection.has_header() => ADDRESS_WITH_HEADER_HELP.into(),

            Self::Address => ADDRESS_HELP.into(),

            Self::HeaderName => "Sent with every upload to this address.".into(),

            Self::HeaderValue => {
                format!("Stored on this {} and sent only there.", words::COMPUTER).into()
            }

            Self::ImgurKey => stored("Find it in your Imgur application settings.", "Imgur"),

            Self::PixeldrainKey => {
                stored("Find it in your Pixeldrain account settings.", "Pixeldrain")
            }

            Self::SulKey => stored("Find it in your s-ul account.", "s-ul"),
        }
    }
}

impl<'a> Connection<'a> {
    /// What a configuration says, saved or drafted.
    pub(crate) fn of(config: &'a AppConfig) -> Self {
        Self {
            kind: Some(config.uploader_kind),
            lifetime_seconds: config.lifetime_seconds,
            litterbox: config.litterbox_retention,
            address: &config.uploader_url,
            header_name: &config.upload_header_name,
            header_value: &config.upload_header_value,
            header_endpoint: config.upload_header_endpoint.as_deref().unwrap_or_default(),
            credentials: &config.uploader_credentials,
        }
    }

    /// The same values, seen by another host. Every host keeps its own key.
    pub(crate) const fn for_host(self, kind: UploaderKind) -> Self {
        Self {
            kind: Some(kind),
            ..self
        }
    }

    /// Whether a field was filled in, whatever it says.
    pub(crate) fn has(&self, field: HostField) -> bool {
        !self.value(field).trim().is_empty()
    }

    pub(super) fn value(&self, field: HostField) -> &'a str {
        match field {
            HostField::Address => self.address,
            HostField::HeaderName => self.header_name,
            HostField::HeaderValue => self.header_value,
            HostField::ImgurKey => &self.credentials.imgur,
            HostField::PixeldrainKey => &self.credentials.pixeldrain,
            HostField::SulKey => &self.credentials.sul,
        }
    }

    /// What the field shows. A header that does not exist yet has its usual name already.
    pub(super) fn shown(&self, field: HostField) -> &'a str {
        if field == HostField::HeaderName && !self.has_header() {
            USUAL_HEADER
        } else {
            self.value(field)
        }
    }

    /// Whether the value of a field is hidden like a password.
    ///
    /// The address of a server can hold a password as well, or a key.
    pub(super) fn is_secret(&self, field: HostField) -> bool {
        match field {
            HostField::Address => address_without_secrets(self.address) != self.address.trim(),
            HostField::HeaderName => false,
            _ => true,
        }
    }

    /// How long links of any host work with the drafted times.
    pub(crate) fn link_time(&self, kind: UploaderKind) -> LinkTime {
        LinkTime::new(kind, self.lifetime_seconds, self.litterbox)
    }

    /// Whether a header was entered, perhaps only one half of it.
    pub(crate) fn has_header(&self) -> bool {
        !self.header_name.trim().is_empty() || !self.header_value.is_empty()
    }

    /// Where the key for the chosen host is typed.
    ///
    /// The own server gets it in a header, unless there is only a login in its address.
    pub(crate) fn key_field(&self) -> Option<HostField> {
        match self.kind? {
            kind @ UploaderKind::Custom => {
                let has_only_login = !self.has_header() && self.target(kind).has_login();

                Some(if has_only_login {
                    HostField::Address
                } else {
                    HostField::HeaderValue
                })
            }

            kind => HostField::key_of(kind),
        }
    }

    /// The name of the header, which is no secret.
    pub(crate) const fn header_name(&self) -> &'a str {
        self.header_name.trim_ascii()
    }

    /// What everybody on the way to the own server could read, as a warning.
    pub(crate) fn open_to_others(&self) -> Option<&'static str> {
        self.is_unencrypted().then(|| {
            if self.has_header() {
                "Without https://, others on the network can read the file and the header."
            } else {
                "Without https://, others on the network can read the file."
            }
        })
    }

    /// The half of the header that is missing, if the other one is there.
    ///
    /// Without uploads anything else can be completed later. This would look like a saved key.
    pub(crate) fn half_header(&self) -> Option<Problem> {
        let has_name = !self.header_name().is_empty();
        let has_value = !self.header_value.trim().is_empty();
        let (field, words) = match (has_name, has_value) {
            (true, false) => (
                HostField::HeaderValue,
                "Enter a header value, or remove the header name",
            ),

            (false, true) => (
                HostField::HeaderName,
                "Enter a header name, or remove the header value",
            ),

            _ => return None,
        };

        (self.kind == Some(UploaderKind::Custom)).then(|| Problem {
            field: Some(field),
            words: words.into(),
        })
    }

    /// What has to be done before the chosen host can be used.
    pub(crate) fn problem(&self) -> Option<Problem> {
        let kind = self.kind?;

        if kind.retirement_message().is_some() {
            let name = kind.name();

            return Some(Problem {
                field: None,
                words: format!("{name} is no longer available. Choose another host").into(),
            });
        }

        let key = HostField::key_of(kind).filter(|field| self.value(*field).trim().is_empty());

        if let Some(field) = key {
            let label = field.label();

            return Some(Problem {
                field: Some(field),
                words: format!("Enter your {label}").into(),
            });
        }

        if kind == UploaderKind::Custom {
            return self.server_problem();
        }

        // The core has the last word, so a rule that is unknown here is not lost.
        self.target(kind).validate().err().map(|error| Problem {
            field: HostField::key_of(kind),
            words: if kind == UploaderKind::Imgur {
                // It is sent in a header, and that does not take every letter.
                "Remove unsupported characters from the Imgur client ID".into()
            } else {
                words::headline(&error.to_string())
            },
        })
    }

    fn is_unencrypted(&self) -> bool {
        self.kind == Some(UploaderKind::Custom)
            && url::Url::parse(self.address.trim()).is_ok_and(|address| {
                let is_local = match address.host() {
                    Some(url::Host::Domain(name)) => name == "localhost",
                    Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
                    Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
                    None => true,
                };

                address.scheme() == "http" && !is_local
            })
    }

    fn server_problem(&self) -> Option<Problem> {
        let problem = |field, words: &'static str| {
            Some(Problem {
                field: Some(field),
                words: words.into(),
            })
        };
        let name = self.header_name();

        if self.address.trim().is_empty() {
            return problem(HostField::Address, "Enter your server address");
        }

        if canonical_uploader_endpoint(self.address).is_err() {
            return problem(
                HostField::Address,
                "Enter a full address that starts with https://",
            );
        }

        if name.is_empty()
            && let Some(problem) = self.half_header()
        {
            return Some(problem);
        }

        if validate_upload_header(name, "").is_err() {
            return Some(Problem {
                field: Some(HostField::HeaderName),
                words: if is_header_name(name) {
                    // The core keeps the names for itself that every upload needs.
                    format!("Choose another header name, ShareR sets {name} itself").into()
                } else {
                    "Use only letters, digits, and hyphens in the header name".into()
                },
            });
        }

        if validate_upload_header(name, self.header_value).is_err() {
            return problem(
                HostField::HeaderValue,
                "Remove unsupported characters from the header value",
            );
        }

        if let Some(problem) = self.half_header() {
            return Some(problem);
        }

        let target = self.target(UploaderKind::Custom);

        if target.has_two_logins() {
            return problem(
                HostField::HeaderName,
                "Remove this header, or the name and password in the address",
            );
        }

        // All that is left is a header that was entered for another address.
        target.validate().err().and_then(|_| {
            problem(
                HostField::HeaderName,
                "Enter the header again for this address",
            )
        })
    }

    fn target(&self, kind: UploaderKind) -> UploadTarget {
        UploadTarget {
            kind,
            litterbox_retention: self.litterbox,
            custom_url: self.address.trim().to_owned(),
            credential: self.credentials.for_provider(kind).trim().to_owned(),
            header_name: self.header_name().to_owned(),
            header_value: self.header_value.to_owned(),
            header_endpoint: self.header_endpoint.to_owned(),
        }
    }
}

impl std::fmt::Debug for Connection<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Connection")
            .field("kind", &self.kind)
            .field("lifetime_seconds", &self.lifetime_seconds)
            .field("litterbox", &self.litterbox)
            .finish_non_exhaustive()
    }
}

/// The usual name alone is no header, because nobody has typed it.
fn set_header_name(draft: &mut AppConfig, name: String) {
    draft.upload_header_name = if draft.upload_header_value.is_empty() && name == USUAL_HEADER {
        String::new()
    } else {
        name
    };
}

/// The usual name comes and goes with the key, unless there is another one.
fn set_header_value(draft: &mut AppConfig, value: String) {
    let name = &mut draft.upload_header_name;

    if value.is_empty() && name == USUAL_HEADER {
        name.clear();
    } else if !value.is_empty() && draft.upload_header_value.is_empty() && name.trim().is_empty() {
        USUAL_HEADER.clone_into(name);
    }

    draft.upload_header_value = value;
}

/// Whether HTTP allows such a name. It has a few more signs than anybody uses.
fn is_header_name(name: &str) -> bool {
    name.bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADDRESS: &str = "https://uploads.example/upload";

    fn connection(credentials: &ProviderCredentials) -> Connection<'_> {
        Connection {
            kind: Some(UploaderKind::Custom),
            lifetime_seconds: 0,
            litterbox: LitterboxRetention::default(),
            address: ADDRESS,
            header_name: "",
            header_value: "",
            header_endpoint: "",
            credentials,
        }
    }

    fn field(connection: &Connection<'_>) -> Option<HostField> {
        let problem = connection.problem();
        let kind = connection.kind.unwrap();

        assert_eq!(
            problem.is_some(),
            connection.target(kind).validate().is_err(),
            "the core has to agree: {problem:?}"
        );

        problem.and_then(|problem| problem.field)
    }

    #[test]
    fn a_problem_names_the_field_that_solves_it() {
        let credentials = ProviderCredentials::default();
        let ready = connection(&credentials);

        assert_eq!(field(&ready), None);
        assert_eq!(
            field(&Connection {
                address: " ",
                ..ready
            }),
            Some(HostField::Address)
        );
        assert_eq!(
            field(&Connection {
                address: "uploads.example",
                ..ready
            }),
            Some(HostField::Address)
        );
        assert_eq!(
            field(&Connection {
                kind: Some(UploaderKind::Pixeldrain),
                ..ready
            }),
            Some(HostField::PixeldrainKey)
        );
    }

    #[test]
    fn a_header_is_checked_part_by_part() {
        let credentials = ProviderCredentials::default();
        let ready = connection(&credentials);
        let header = |name, value, endpoint| {
            field(&Connection {
                header_name: name,
                header_value: value,
                header_endpoint: endpoint,
                ..ready
            })
        };

        assert_eq!(header("Authorization", "token", ADDRESS), None);
        assert_eq!(header("", "", ""), None);
        assert_eq!(header("", "token", ADDRESS), Some(HostField::HeaderName));
        assert_eq!(
            header("Host", "token", ADDRESS),
            Some(HostField::HeaderName)
        );
        assert_eq!(
            header("X-Key", "line\nbreak", ADDRESS),
            Some(HostField::HeaderValue)
        );
        assert_eq!(
            header("X-Key", "token", "https://other.example/"),
            Some(HostField::HeaderName)
        );
    }

    #[test]
    fn a_second_login_is_not_taken_for_a_header_of_another_address() {
        let credentials = ProviderCredentials::default();
        let address = "https://user:password@uploads.example/upload";
        let both = Connection {
            address,
            header_name: "authorization",
            header_value: "token",
            header_endpoint: address,
            ..connection(&credentials)
        };

        assert_eq!(field(&both), Some(HostField::HeaderName));
        assert!(both.problem().unwrap().words.starts_with("Remove this"));
    }

    #[test]
    fn a_key_that_cannot_be_sent_is_named_at_its_field() {
        let credentials = ProviderCredentials {
            imgur: "client\nid".to_owned(),
            ..ProviderCredentials::default()
        };
        let imgur = Connection {
            kind: Some(UploaderKind::Imgur),
            ..connection(&credentials)
        };
        let words = imgur.problem().unwrap().words;

        assert_eq!(field(&imgur), Some(HostField::ImgurKey));
        assert!(words.starts_with("Remove unsupported"), "{words}");
    }

    /// The core sends an empty value, and would take a key for the name of a header.
    #[test]
    fn a_header_needs_both_halves() {
        let credentials = ProviderCredentials::default();
        let half = |name, value| {
            let connection = Connection {
                header_name: name,
                header_value: value,
                header_endpoint: ADDRESS,
                ..connection(&credentials)
            };

            assert_eq!(connection.half_header(), connection.problem());
            connection.problem().and_then(|problem| problem.field)
        };

        assert_eq!(half("abc123", ""), Some(HostField::HeaderValue));
        assert_eq!(half("X-Token", " "), Some(HostField::HeaderValue));
        assert_eq!(half("", "token"), Some(HostField::HeaderName));
        assert_eq!(half(" ", "token"), Some(HostField::HeaderName));
        assert_eq!(half("X-Token", "token"), None);
    }

    #[test]
    fn a_key_alone_gets_the_usual_name() {
        let mut draft = AppConfig::default();
        let header = |draft: &AppConfig| {
            (
                draft.upload_header_name.clone(),
                draft.upload_header_value.clone(),
            )
        };
        let pair = |name: &str, value: &str| (name.to_owned(), value.to_owned());

        set_header_name(&mut draft, USUAL_HEADER.to_owned());
        assert_eq!(header(&draft), pair("", ""));

        set_header_value(&mut draft, "token".to_owned());
        assert_eq!(header(&draft), pair(USUAL_HEADER, "token"));

        // Whoever empties the name of a key is about to type another one.
        set_header_name(&mut draft, String::new());
        set_header_value(&mut draft, "token2".to_owned());
        assert_eq!(header(&draft), pair("", "token2"));

        set_header_name(&mut draft, USUAL_HEADER.to_owned());
        set_header_value(&mut draft, String::new());
        assert_eq!(header(&draft), pair("", ""));

        set_header_name(&mut draft, "X-Token".to_owned());
        set_header_value(&mut draft, "token".to_owned());
        set_header_value(&mut draft, String::new());
        assert_eq!(header(&draft), pair("X-Token", ""));
    }

    #[test]
    fn a_retired_host_can_only_be_replaced() {
        let credentials = ProviderCredentials::default();

        for kind in [
            UploaderKind::Vgy,
            UploaderKind::Uguu,
            UploaderKind::TransferSh,
        ] {
            let retired = Connection {
                kind: Some(kind),
                ..connection(&credentials)
            };

            assert_eq!(field(&retired), None);
            assert!(retired.problem().unwrap().words.contains("another host"));
        }
    }

    #[test]
    fn only_a_remote_address_without_encryption_is_worth_a_warning() {
        let credentials = ProviderCredentials::default();
        let warns = |address| {
            Connection {
                address,
                ..connection(&credentials)
            }
            .is_unencrypted()
        };

        assert!(warns("http://uploads.example/upload"));
        assert!(!warns(ADDRESS));
        assert!(!warns("http://localhost:8080/upload"));
        assert!(!warns("http://127.0.0.1/upload"));
        assert!(!warns("uploads.example"));
    }

    #[test]
    fn debug_output_never_contains_what_was_typed() {
        let credentials = ProviderCredentials {
            imgur: "private-key".to_owned(),
            ..ProviderCredentials::default()
        };
        let connection = Connection {
            header_value: "private-token",
            address: "https://user:private@uploads.example",
            ..connection(&credentials)
        };

        assert!(!format!("{connection:?}").contains("private"));
    }
}
