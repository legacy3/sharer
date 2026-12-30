use reqwest::StatusCode;

use super::{super::MAX_RESPONSE_BYTES, *};

fn told(target: &UploadTarget, answer: &str) -> String {
    let error = target.refused(StatusCode::CONFLICT, answer.as_bytes());

    format!("{error:#}")
}

#[test]
fn a_secret_is_hidden_however_the_host_writes_it() {
    let mut target = UploadTarget {
        custom_url: "https://files.example/up".to_owned(),
        ..UploadTarget::default()
    };

    target
        .authorize_custom_header("Authorization", "Bearer fake/tok+en&7")
        .unwrap();

    for written in [
        "fake/tok+en&7",
        // JSON, also within a text that is JSON itself.
        r"fake\/tok+en&7",
        r"fake\u002Ftok\u002ben\u00267",
        r"fake\\\/tok+en&7",
        // An address.
        "fake%2Ftok%2Ben%267",
        "fake%2ftok%2ben%267",
        "fake%252Ftok%252Ben%25267",
        // A web page.
        "fake&#x2F;tok&#43;en&amp;7",
    ] {
        for answer in [
            format!(r#"{{"message":"No such key: {written}."}}"#),
            format!("No such key: {written}."),
        ] {
            assert_eq!(
                told(&target, &answer),
                "the host refused the upload: No such key: (hidden).: \
                 HTTP 409: No such key: (hidden).",
                "{answer}"
            );
        }
    }

    assert_eq!(
        told(&target, r#"{"code":17,"sent":["Bearer fake\/tok+en&7"]}"#),
        r#"the host refused the upload: HTTP 409: {"code":17,"sent":["(hidden)"]}"#
    );
}

#[test]
fn every_part_of_an_address_that_can_be_a_key_is_hidden() {
    let target = UploadTarget {
        custom_url: "https://fake-user:p%40ss+word@files.example/up?fake-key&page=2".to_owned(),
        ..UploadTarget::default()
    };

    assert_eq!(
        target.without_secrets("fake-user, p@ss+word, p%40ss+word, fake-key, page 2"),
        "(hidden), (hidden), (hidden), (hidden), page 2"
    );
    // This is what the client makes of the first two.
    assert_eq!(
        target.without_secrets("Basic ZmFrZS11c2VyOnBAc3Mrd29yZA=="),
        "Basic (hidden)"
    );
}

#[test]
fn an_address_is_shown_without_what_can_be_a_key() {
    for (address, shown) in [
        (" https://files.example ", "https://files.example"),
        ("files.example/up", "files.example/up"),
        (
            "https://name:fake-password@files.example:8443/up?key=fake#part",
            "https://files.example:8443/up",
        ),
        (
            "https://fake-key@files.example/up",
            "https://files.example/up",
        ),
        ("name:fake-password@files.example/up", "(hidden)"),
        ("https://name:fake/password@files.example", "(hidden)"),
        ("files.example/up?mail=a@files.example&key=fake", "(hidden)"),
    ] {
        assert_eq!(address_without_secrets(address), shown);
    }
}

#[test]
fn a_link_that_deletes_is_left_out() {
    let target = UploadTarget::default();

    for (answer, details) in [
        (
            r#"{"data":{"deleteLink":"https:\/\/files.example\/d\/fake","link":"https://files.example/a"}}"#,
            r#"{"data":{"deleteLink":"(hidden)","link":"https://files.example/a"}}"#,
        ),
        (
            r#"{"deletion":{"id":17,"urls":["https://files.example/d/fake"]},"model_name":"a"}"#,
            r#"{"deletion":{"id":"(hidden)","urls":["(hidden)"]},"model_name":"a"}"#,
        ),
        (
            r#"{"message":"It exists. Delete it at https:\/\/files.example\/delete\/fake first."}"#,
            "It exists. Delete it at (hidden) first.",
        ),
        (
            r#"Warning in line 7 {"url":"https:\/\/files.example\/Remove?key=fake"}"#,
            r#"Warning in line 7 {"url":"(hidden)"}"#,
        ),
        // The host can repeat it where no word tells what it does.
        (
            r#"{"deleteLink":"https://files.example/d/fake","message":"Exists. Manage it at https:\/\/files.example\/d\/fake."}"#,
            "Exists. Manage it at (hidden).",
        ),
        (
            r#"{"del_url":"https://files.example/d/fake/","sent":["http://files.example:80/d/fake?a","/d%2Ffake"]}"#,
            r#"{"del_url":"(hidden)","sent":["http://files.example:80(hidden)?a","(hidden)"]}"#,
        ),
        (
            r#"{"destroy":"https:\/\/files.example\/destroy\/fake","link":"https://files.example/a"}"#,
            r#"{"destroy":"(hidden)","link":"https://files.example/a"}"#,
        ),
        (
            r#"{"data":{"deletehash":"fake-hash","id":17},"error":"fake-hash is in use"}"#,
            "(hidden) is in use",
        ),
        (
            r#"{"message":"Delete it at https://files.example/d/fake","manage":"https://files.example/d/fake","code":17}"#,
            "Delete it at (hidden)",
        ),
        (
            r#"{"code":17,"manage":"https://files.example/d/fake","sent":"{\"removal\":\"https://files.example/d/fake\"}"}"#,
            r#"{"code":17,"manage":"(hidden)","sent":"{\"removal\":\"(hidden)\"}"}"#,
        ),
        (
            r#"Warning in {main} {"deletion":{"key":"fake-key"},"manage":"fake-key"}"#,
            r#"Warning in {main} {"deletion":{"key":"(hidden)"},"manage":"(hidden)"}"#,
        ),
        // A short word is no secret, but it occurs in others.
        (
            r#"{"deleted":"no","message":"There is no space."}"#,
            "There is no space.",
        ),
        // Many of these links look like any other one.
        (
            r#"Warning in line 7 {"deleteLink":"https:\/\/files.example\/d\/fake"}"#,
            r#"Warning in line 7 {"deleteLink":"(hidden)"}"#,
        ),
        (
            r#"Warning in line 7 {"del_url":"https:\/\/files.example\/d\/fake"}"#,
            r#"Warning in line 7 {"del_url":"(hidden)"}"#,
        ),
        (
            r#"{"error":"{\"deleteLink\":\"https://files.example/d/fake\"}"}"#,
            r#"{"deleteLink":"(hidden)"}"#,
        ),
        (
            r#"{"message":"It exists. Delete it at https://files.example/d/fake first."}"#,
            "It exists. Delete it at (hidden) first.",
        ),
        (
            "It exists, see https://files.example/a. Remove it at https://files.example/d/fake.",
            "It exists, see (hidden) Remove it at (hidden)",
        ),
    ] {
        let told = told(&target, answer);

        assert!(told.ends_with(&format!(": HTTP 409: {details}")), "{told}");
        assert!(!told.contains("fake"), "{told}");
    }

    // Any other link can help.
    assert!(told(&target, "Ask at https://files.example/help").contains("https://"));
}

/// Hosts also tell there when a file is deleted, or what is wrong with a setting.
#[test]
fn plain_words_about_a_deletion_leave_the_explanation_readable() {
    for (answer, details) in [
        (
            r#"{"message":"The delete after field must be an integer.","errors":{"delete_after":["The delete after field must be an integer."]}}"#,
            "The delete after field must be an integer.",
        ),
        (
            r#"{"deletion":"Anonymous uploads can\u2019t be deleted.","error":"Anonymous uploads can\u2019t be deleted."}"#,
            "Anonymous uploads can\u{2019}t be deleted.",
        ),
        (
            r#"{"message":"The delete token field is required.","errors":{"delete_token":["The delete token field is required."]}}"#,
            "The delete token field is required.",
        ),
        (
            r#"{"removal":"The `delete_after` parameter doesn't take a non-negative number (optional).","message":"The `delete_after` parameter doesn't take a non-negative number (optional)."}"#,
            "The `delete_after` parameter doesn't take a non-negative number (optional).",
        ),
        (
            r#"{"message":"The delete after must be between 1 and 365 days.","errors":{"delete_after":["The delete after must be between 1 and 365 days."]}}"#,
            "The delete after must be between 1 and 365 days.",
        ),
        (
            r#"{"deletion":"You do not have permission to remove this file.","message":"You do not have permission to remove this file."}"#,
            "You do not have permission to remove this file.",
        ),
        (
            r#"{"delete_after":"30 days","message":"No file is kept for 30 days."}"#,
            "No file is kept for 30 days.",
        ),
        (
            r#"{"delete_after":365,"removal":"auto","message":"Files are deleted automatically after 365 days."}"#,
            "Files are deleted automatically after 365 days.",
        ),
        (
            r#"{"deletion":"fail","message":"Upload failed."}"#,
            "Upload failed.",
        ),
        (
            r#"{"delete_url":"https://files.example/delete/?days=30&action=remove&until=2026-01-01","message":"Delete or remove a file within 30 days, until 2026-01-01."}"#,
            "Delete or remove a file within 30 days, until 2026-01-01.",
        ),
        (
            r#"{"delete_url":"https://files.example/2026/01/fake-token","message":"The quota is full until 2026-02-01."}"#,
            "The quota is full until 2026-02-01.",
        ),
        // Only the word that can be a key is missing.
        (
            r#"{"deletion":"Only moderators can delete this file.","message":"Only moderators can delete this file."}"#,
            "Only (hidden) can delete this file.",
        ),
        (
            r#"{"success":false,"delete":"failed","message":"Upload failed: disk full"}"#,
            "Upload failed: disk full",
        ),
        (
            r#"{"deletion":"Failed.","message":"Upload Failed."}"#,
            "Upload Failed.",
        ),
        (
            r#"{"delete_at":"2026-01-01","message":"The quota is full until 2026-01-01"}"#,
            "The quota is full until 2026-01-01",
        ),
        (
            r#"{"delete_at":["2026-01-01T10:20:30Z","2026-01-01 10:20:30"],"message":"Full until 2026-01-01T10:20:30Z, or 2026-01-01 10:20:30."}"#,
            "Full until 2026-01-01T10:20:30Z, or 2026-01-01 10:20:30.",
        ),
    ] {
        let told = told(&UploadTarget::default(), answer);

        assert!(told.ends_with(&format!(": HTTP 409: {details}")), "{told}");
    }
}

#[test]
fn whatever_can_be_a_key_is_hidden_wherever_the_host_repeats_it() {
    for key in [
        "kXhqTzPw",
        "KXHQTZPW",
        "Kxhqtzpw",
        "kxhqtzpw",
        // Some hosts make keys that can be pronounced.
        "ovokucoxuy",
        "correct-horse-battery",
        "failedkx",
        "failed-kX",
        "20260101",
        "2026-01-01kx",
        "2026-99-99",
        "1234-5678-9012",
        "/d/fake",
        "files.example/d/fake",
        // Groups are easier to read, and each of them can be short.
        "1234 5678 9012",
        "AB 12 CD 34",
        "kXhq TzPw aBcD",
        "kxhqtz pwvbnm",
        "correct horse battery staple",
    ] {
        for answer in [
            format!(r#"{{"delete":"{key}","message":"It exists as {key}."}}"#),
            format!(r#"{{"delete":["failed","{key}"],"message":"It exists as {key}."}}"#),
            // The sentence itself is repeated.
            format!(
                r#"{{"removal":"Its key is {key}, keep it.","message":"Its key is {key}, keep it."}}"#
            ),
            format!(r#"{{"delete":"{key}"}}"#),
        ] {
            let told = told(&UploadTarget::default(), &answer);

            assert!(!told.contains(key), "{told}");
            assert!(told.contains(HIDDEN), "{told}");
        }
    }
}

#[test]
fn a_key_with_spaces_is_hidden_as_a_whole_even_if_a_part_of_it_is_a_plain_word() {
    for key in ["AB 12 IN 34", "correct server battery staple"] {
        let answer = format!(r#"{{"delete_key":"{key}","message":"It exists as {key}."}}"#);
        let told = told(&UploadTarget::default(), &answer);

        assert!(told.ends_with("HTTP 409: It exists as (hidden)."), "{told}");
    }
}

#[test]
fn a_key_within_a_sentence_about_a_deletion_is_hidden_wherever_it_is_repeated() {
    for key in [
        "kXhqTzPw",
        "KXHQTZPW",
        "kxhqtzpw",
        "del_kxhqtzpw",
        "c0ffee",
        "/d/fake",
        "48213",
        "1234 5678",
        "AB 12 CD 34",
        "correct horse battery staple",
        // These are no links.
        "Xk82jQhttp",
        "abhttp12xyz9",
    ] {
        let sentence = format!("It can be opened with {key}.");
        let answer = format!(r#"{{"deletion":"{sentence}","message":"{sentence}"}}"#);
        let told = told(&UploadTarget::default(), &answer);

        assert!(
            told.ends_with("HTTP 409: It can be opened with (hidden)."),
            "{told}"
        );
    }
}

/// Nobody can list all the words for it in all languages.
#[test]
fn a_key_is_hidden_whatever_a_sentence_calls_it() {
    for (sentence, key) in [
        ("Delete passcode: kxhqtzpw", "kxhqtzpw"),
        ("Delete tokens: kxhqtzpw", "kxhqtzpw"),
        ("The deletehash is kxhqtzpw.", "kxhqtzpw"),
        ("Its PIN is 48213.", "48213"),
        ("Der L\u{f6}schcode lautet kxhqtzpw.", "kxhqtzpw"),
        ("Delete it with <b>kxhqtzpw</b>.", "kxhqtzpw"),
    ] {
        for message in [sentence, &format!("It exists as {key}.")] {
            let answer = serde_json::json!({ "removal": sentence, "message": message }).to_string();
            let told = told(&UploadTarget::default(), &answer);

            assert!(!told.contains(key), "{told}");
            assert!(told.contains(HIDDEN), "{told}");
        }
    }
}

#[test]
fn a_link_within_a_sentence_about_a_deletion_is_hidden_wherever_it_is_repeated() {
    for sentence in [
        r"Open https:\/\/files.example\/d\/fake now.",
        "Open (https://files.example/d/fake) now.",
        "<a href='https://files.example/d/fake'>Open it</a> now.",
        "<a href=https://files.example/d/fake>Open it</a> now.",
    ] {
        let answer = format!(
            r#"{{"deletion":"{sentence}","message":"Exists, see https://files.example/d/fake or /d/fake."}}"#
        );
        let told = told(&UploadTarget::default(), &answer);

        assert!(
            told.ends_with("HTTP 409: Exists, see (hidden) or (hidden)."),
            "{told}"
        );
    }
}

#[test]
fn a_deletion_link_is_hidden_also_if_the_host_repeats_it_in_another_way() {
    for (link, same) in [
        (
            "files.example?key=fake-token",
            "files.example/?key=fake-token",
        ),
        (
            "files.example/?key=fake-token",
            "FILES.example:443?key=fake-token",
        ),
        (
            "files.example/d?id=17&key=fake-token",
            "files.example/d/?key=fake-token&id=17",
        ),
        (
            "files.example/d/fake-token?view=page",
            "files.example/d/fake-token/?view=text",
        ),
        (
            "files.example/d/fake-token/",
            "files.example/manage//fake-token",
        ),
        (
            "files.example/?fake-token",
            "files.example/index.php?fake-token",
        ),
        ("files.example/a#fake-token", "files.example/a/#fake-token"),
        (
            "files.example/d?key=fake%2Dtoken",
            "files.example/d/?key=fake-token",
        ),
    ] {
        for deletion in [
            format!("https://{link}"),
            format!("Open https://{link} now."),
            link.to_owned(),
        ] {
            let answer = serde_json::json!({
                "deleteLink": deletion,
                "message": format!("Manage it at https://{same}"),
            });
            let told = told(&UploadTarget::default(), &answer.to_string());

            assert!(!told.contains("fake-token"), "{told}");
            assert!(told.contains("Manage it at https://"), "{told}");
            assert!(told.contains(HIDDEN), "{told}");
        }
    }
}

/// Only the words of the sentence tell that the link deletes something.
#[test]
fn a_link_near_a_word_about_deletion_is_hidden_also_in_another_way() {
    for (link, same) in [
        (
            "files.example?key=fake-token",
            "files.example/?key=fake-token",
        ),
        (
            "files.example/d/fake-token?view=page",
            "files.example/d/fake-token/?view=text",
        ),
    ] {
        let answer = format!(
            r#"{{"info":"Delete it at https://{link}","message":"Manage it at https://{same}"}}"#
        );
        let told = told(&UploadTarget::default(), &answer);

        assert!(!told.contains("fake-token"), "{told}");
        assert!(told.contains("Manage it at https://"), "{told}");
    }
}

#[test]
fn a_short_key_is_hidden_wherever_it_is_repeated() {
    for (deletion, key) in [
        (r#""deleteKey":"a1B2""#, "a1B2"),
        (r#""deleteKey":"kxhq""#, "kxhq"),
        (r#""delete":{"pin":"4821"}"#, "4821"),
        (r#""delete":{"pin":4821}"#, "4821"),
        (r#""deleteLink":"https://files.example?key=a1B2""#, "a1B2"),
        (r#""deleteLink":"https://files.example/a1B2/""#, "a1B2"),
        (
            r#""deleteLink":"https://files.example/20kX/delete""#,
            "20kX",
        ),
    ] {
        let answer =
            format!(r#"{{{deletion},"message":"Manage at https://files.example/d/{key}"}}"#);
        let told = told(&UploadTarget::default(), &answer);

        assert!(!told.contains(key), "{told}");
        assert!(
            told.contains("HTTP 409: Manage at https://files.example/d"),
            "{told}"
        );
    }
}

#[test]
fn a_link_is_the_same_however_the_host_writes_it() {
    let deletion = "https://files.example/d/fake-token";

    for same in [
        deletion,
        "http://files.example/d/fake-token",
        "https://FILES.example:443/d/fake-token/?",
        "https://files.example/d/fake%2Dtoken#top",
    ] {
        assert!(is_same_link(same, deletion), "{same}");
        assert!(is_same_link(deletion, same) || same.contains('#'), "{same}");
    }

    for other in [
        "https://files.example/d",
        "https://files.example/fake-token",
        "https://files.example/D/fake-token",
        "https://files.example/d/fake-token?view",
        "https://files.example:8443/d/fake-token",
        "https://api.files.example/d/fake-token",
    ] {
        assert!(!is_same_link(other, deletion), "{other}");
        assert!(!is_same_link(deletion, other), "{other}");
    }

    assert!(is_same_link(
        "https://files.example/d/?key=fake-token&id=17",
        "https://files.example/d?id=17&key=fake-token"
    ));

    // The page gets the key from the part that the host never sees.
    assert!(!is_same_link(
        "https://files.example/a",
        "https://files.example/a#fake-token"
    ));
}

/// Each of them is looked for in the whole answer, and the host decides how long both are.
#[test]
fn an_answer_with_more_deletions_than_can_be_looked_for_is_not_shown() {
    let same = vec!["fake-key"; 7_000];
    let many = (0..=MOST_DELETIONS)
        .map(|index| format!("fake-key-{index}"))
        .collect::<Vec<_>>();
    let links = many
        .iter()
        .map(|key| format!("https://files.example/{key}"))
        .collect::<Vec<_>>();
    let answer = |deletions: Value| {
        serde_json::json!({ "deletion": deletions, "message": "There is no space for fake-key." })
            .to_string()
    };
    let target = UploadTarget::default();

    for (answer, details) in [
        (answer(same.into()), "There is no space for (hidden)."),
        (answer(many[1..].into()), "There is no space for fake-key."),
        (answer(many.as_slice().into()), HIDDEN),
        (answer(many.join(" ").into()), HIDDEN),
        // Another answer within a text counts as well.
        (
            serde_json::json!({ "error": answer(many.as_slice().into()) }).to_string(),
            HIDDEN,
        ),
        (
            format!("Warning in line 7 {}", answer(many.as_slice().into())),
            HIDDEN,
        ),
        (format!("Delete one of {}", links.join(" ")), HIDDEN),
    ] {
        let told = told(&target, &answer);

        assert!(told.ends_with(&format!(": HTTP 409: {details}")), "{told}");
    }
}

/// The desktop build can read raw JSON, and `serde_json` once used up the stack with texts like this.
#[test]
fn an_answer_with_many_layers_of_raw_json_is_read_with_little_stack() {
    let mut answer = "1".to_owned();

    for _ in 0..60 {
        let text = format!("{}{answer}{}", "[".repeat(100), "]".repeat(100))
            .replace('\\', "\\u005c")
            .replace('"', "\\u0022");

        answer = format!(r#"{{"$serde_json::private::RawValue":"{text}"}}"#);
    }

    let told = told(&UploadTarget::default(), &answer);

    assert!(answer.len() < MAX_RESPONSE_BYTES);
    assert!(told.contains(": HTTP 409: "), "{told}");
}
