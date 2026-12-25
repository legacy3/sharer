use super::*;

fn saved_custom_header() -> AppConfig {
    AppConfig {
        uploader_url: "https://uploads.example/upload".to_owned(),
        upload_header_name: "X-Api-Key".to_owned(),
        upload_header_value: "fake-saved-secret".to_owned(),
        upload_header_endpoint: Some("https://uploads.example/upload".to_owned()),
        ..AppConfig::default()
    }
}

#[test]
fn cli_endpoint_overrides_drop_saved_headers_including_during_initialization() {
    let config = saved_custom_header();
    let cli =
        Cli::try_parse_from(["ShareR", "--uploader-url", "https://other.example/upload"]).unwrap();
    let target = upload_target_for_command(&cli, &config).unwrap();

    assert_eq!(target.header_name, "");
    assert_eq!(target.header_value, "");
    assert_eq!(target.header_endpoint, "");

    let cli = Cli::try_parse_from(["ShareR", "--init", "https://other.example/upload"]).unwrap();
    let target = initialized_upload_target(cli.init.as_deref().unwrap(), &cli, &config).unwrap();

    assert_eq!(target.header_name, "");
    assert_eq!(target.header_value, "");
    assert_eq!(config.upload_header_value, "fake-saved-secret");
}

#[test]
fn an_address_that_lacks_its_beginning_does_not_bring_its_keys_into_the_error() {
    let address = "name:fake-password@files.example/up?key=fake-secret";
    let cli = Cli::try_parse_from(["ShareR", "--init", address]).unwrap();
    let error = initialized_upload_target(address, &cli, &AppConfig::default()).unwrap_err();

    assert_eq!(error.to_string(), "unknown uploader '(hidden)'");
}

#[test]
fn cli_explicit_header_authorizes_the_new_endpoint() {
    let config = saved_custom_header();
    let cli = Cli::try_parse_from([
        "ShareR",
        "--uploader-url",
        "https://other.example/upload",
        "--header",
        "X-Api-Key: fake-explicit-secret",
    ])
    .unwrap();
    let target = upload_target_for_command(&cli, &config).unwrap();

    assert_eq!(target.header_value, "fake-explicit-secret");
    assert_eq!(target.header_endpoint, "https://other.example/upload");
    assert!(target.validate().is_ok());
}

#[test]
fn cli_equivalent_endpoint_keeps_its_authorized_header() {
    let config = saved_custom_header();
    let cli = Cli::try_parse_from([
        "ShareR",
        "--uploader-url",
        "HTTPS://Uploads.Example:443/upload#display",
    ])
    .unwrap();

    assert_eq!(
        upload_target_for_command(&cli, &config)
            .unwrap()
            .header_value,
        "fake-saved-secret"
    );
}
