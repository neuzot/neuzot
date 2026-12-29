use super::*;

#[test]
fn save_replies_preserve_busy_conflict_and_unknown_outcomes() {
    use neuzot_config::SaveFailure;
    for (reply, reason) in [
        (Reply::Busy, SaveFailure::LockBusy),
        (Reply::Conflict, SaveFailure::Stale),
        (Reply::Failed, SaveFailure::Unconfirmed),
    ] {
        let (mut writer, mut reader) = UnixStream::pair().unwrap();
        send(&mut writer, &reply).unwrap();
        let error = save_result(receive(&mut reader).unwrap()).unwrap_err();
        assert_eq!(SaveFailure::classify(&error), reason);
    }
}
