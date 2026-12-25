use offleash_core::messages::Messages;
use tempfile::TempDir;

fn texts(messages: &Messages) -> Vec<String> {
    let messages = messages.read().unwrap().into_iter();
    messages.map(|message| message.text).collect()
}

#[test]
fn messages_can_be_read_again_with_the_newest_first() {
    let data = TempDir::new().unwrap();
    let messages = Messages::new(data.path().into());
    assert!(texts(&messages).is_empty());

    messages.add("It crashed", 2).unwrap();
    messages.add("0.3.0 is out", 2).unwrap();
    // Told again after a restart.
    messages.add("It crashed", 2).unwrap();
    assert_eq!(texts(&messages), ["It crashed", "0.3.0 is out"]);

    messages.add("It is installed", 2).unwrap();
    assert_eq!(texts(&messages), ["It is installed", "It crashed"]);
}
