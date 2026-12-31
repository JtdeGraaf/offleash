use std::path::PathBuf;

use offleash_core::open_tabs::{OpenTabs, SavedTab, SavedTabs, SavedTogether};
use tempfile::TempDir;

#[test]
fn the_last_saved_tabs_come_back_in_order() {
    let folder = TempDir::new().unwrap();
    let mut store = OpenTabs::open(folder.path()).unwrap();
    assert_eq!(store.read().unwrap(), SavedTabs::default());

    let all = SavedTabs {
        tabs: vec![
            tab(Some("login"), true),
            tab(None, true),
            SavedTab {
                together: Some(SavedTogether {
                    number: 3,
                    title: "SHOP-7".to_owned(),
                }),
                ..tab(Some("pay"), false)
            },
        ],
        shown: Some(1),
    };
    store.save(&all).unwrap();
    assert_eq!(OpenTabs::open(folder.path()).unwrap().read().unwrap(), all);

    let fewer = SavedTabs {
        tabs: vec![tab(Some("pay"), false)],
        shown: None,
    };
    store.save(&fewer).unwrap();
    assert_eq!(store.read().unwrap(), fewer);
}

fn tab(branch: Option<&str>, is_checked_out: bool) -> SavedTab {
    SavedTab {
        folder: PathBuf::from("C:/code/shop"),
        branch: branch.map(str::to_owned),
        is_checked_out,
        base: "main".to_owned(),
        together: None,
    }
}
