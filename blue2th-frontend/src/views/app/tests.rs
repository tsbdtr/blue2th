// SPDX-License-Identifier: MIT OR Apache-2.0

use blue2th_proto::ProtocolMismatch;

use super::{backend_error_text, protocol_message, protocol_message_for};
use crate::backend::BackendError;

// Criterion (#196): a refused key reaches the user as the localised
// identity-changed message, which names the fix — pairing again — rather than
// as the error's own English text, which names none. Both locales say "pair"
// ("pair it again", "appairez-le"), so the claim holds whichever one is set.
#[test]
fn test_backend_error_text_of_an_identity_change_says_to_pair_again() {
    let text = backend_error_text(&BackendError::identity_changed());
    assert_ne!(text, crate::backend::IDENTITY_CHANGED);
    assert!(
        text.contains("pair"),
        "the message must name the fix: {text}"
    );
}

// Criterion: any other failure keeps its own wording — here a refused token,
// whose text is `backend::NOT_PAIRED`.
#[test]
fn test_backend_error_text_of_another_failure_keeps_its_own_message() {
    assert_eq!(
        backend_error_text(&BackendError::not_paired()),
        "not paired"
    );
}

// Criterion (#197): a refused pairing — a 401 on `start` or `finish`, or a
// backend confirmation that does not check out — reaches the user as the
// localised refusal, on the surface pairing errors use today, rather than as
// the error's own English text. Both locales name the command that mints a
// new code, `blue2th-server --pair`, so the claim holds whichever is set.
#[test]
fn test_backend_error_text_of_a_refused_pairing_names_the_pair_command() {
    let text = backend_error_text(&BackendError::pairing_refused());
    assert_ne!(text, crate::backend::PAIRING_REFUSED);
    assert!(
        text.contains("blue2th-server --pair"),
        "the message must name the remedy: {text}"
    );
}

// Criterion (#197): a rate-limited pairing (429 on `start`) reaches the user
// as its own localised message — neither the error's English text nor the
// refusal's wording, since waiting, not a new code, is the remedy.
#[test]
fn test_backend_error_text_of_a_rate_limited_pairing_is_its_own_message() {
    let text = backend_error_text(&BackendError::pairing_rate_limited());
    assert_ne!(text, crate::backend::PAIRING_RATE_LIMITED);
    assert_ne!(
        text,
        backend_error_text(&BackendError::pairing_refused()),
        "a rate limit is not a refusal"
    );
    assert!(!text.is_empty());
}

// Criterion (#161): in the browser both protocol mismatches show the one
// message that says to reload the page, word for word, in each language.
#[test]
fn test_protocol_message_in_the_browser_says_to_reload_for_both_mismatches() {
    for (locale, expected) in [
        (
            "fr",
            "La page ne correspond plus à la version du backend. Rechargez la page.",
        ),
        (
            "en",
            "This page no longer matches the backend's version. Reload the page.",
        ),
    ] {
        for mismatch in [
            ProtocolMismatch::BackendTooOld,
            ProtocolMismatch::BackendTooNew,
        ] {
            assert_eq!(
                protocol_message_for(mismatch, true, locale),
                expected,
                "{locale} {mismatch:?}"
            );
        }
    }
}

/// The phone's wording of each mismatch, per locale, as it stood before #161.
const PHONE_MESSAGES: [(&str, ProtocolMismatch, &str); 4] = [
    (
        "fr",
        ProtocolMismatch::BackendTooOld,
        "Ce backend est trop ancien pour l'application. Mettez à jour le backend sur le PC.",
    ),
    (
        "fr",
        ProtocolMismatch::BackendTooNew,
        "Ce backend est plus récent que l'application. Mettez à jour l'application sur le téléphone.",
    ),
    (
        "en",
        ProtocolMismatch::BackendTooOld,
        "This backend is too old for the app. Update the backend on the server.",
    ),
    (
        "en",
        ProtocolMismatch::BackendTooNew,
        "This backend is newer than the app. Update the app on the phone.",
    ),
];

// Criterion (#161): outside the browser both existing messages are unchanged.
// Near-miss: the reload message for everyone, which the test above accepts.
#[test]
fn test_protocol_message_on_the_phone_is_unchanged() {
    for (locale, mismatch, expected) in PHONE_MESSAGES {
        assert_eq!(
            protocol_message_for(mismatch, false, locale),
            expected,
            "{locale} {mismatch:?}"
        );
    }
}

// Criterion (#161): the message the views show on a native build — this host
// one included — is the phone's, whichever locale another test leaves set.
#[test]
fn test_protocol_message_of_a_native_build_is_the_phone_one() {
    for mismatch in [
        ProtocolMismatch::BackendTooOld,
        ProtocolMismatch::BackendTooNew,
    ] {
        let shown = protocol_message(mismatch);
        assert!(
            PHONE_MESSAGES
                .iter()
                .any(|(_, of, text)| *of == mismatch && *text == shown),
            "{mismatch:?}: {shown}"
        );
    }
}
