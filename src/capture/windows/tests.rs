use anyhow::anyhow;
use windows_capture::capture::GraphicsCaptureApiError;

use super::refusal;

#[test]
fn a_session_without_a_display_is_named_in_plain_words() {
    let told = refusal(GraphicsCaptureApiError::ItemConvertFailed);

    assert_eq!(
        told.to_string(),
        "Windows has no display to capture right now"
    );
}

#[test]
fn every_other_reason_of_windows_stays() {
    let told = refusal(GraphicsCaptureApiError::NewHandlerError(anyhow!(
        "no memory"
    )));

    assert!(told.to_string().contains("no memory"), "{told}");
}
