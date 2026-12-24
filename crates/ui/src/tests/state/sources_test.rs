use super::*;

#[test]
fn every_grouping_then_playlists_is_listed_once_with_only_the_shown_one_current() {
    let tabs: Vec<Tab> = Tab::all_tabs().collect();
    assert_eq!(
        tabs.split_last(),
        Some((&Tab::Playlists, &Grouping::ALL.map(Tab::Grouping)[..]))
    );
    let playlists = [None, Some("7".parse().unwrap())].map(|id| Shown::Playlist { id });
    for shown in Grouping::ALL
        .map(Shown::Library)
        .into_iter()
        .chain(playlists)
    {
        let sources = sources(shown);
        assert_eq!(sources.iter().map(|s| s.tab).collect::<Vec<_>>(), tabs);
        let current: Vec<Tab> = sources
            .iter()
            .filter(|s| s.current)
            .map(|s| s.tab)
            .collect();
        let expected = match shown {
            Shown::Library(grouping) => Tab::Grouping(grouping),
            Shown::Playlist { .. } => Tab::Playlists,
        };
        assert_eq!(current, [expected], "{shown:?}");
        assert_eq!(
            std::mem::discriminant(&expected.source()),
            std::mem::discriminant(&shown)
        );
    }
}

#[test]
fn every_tab_has_a_title_and_an_id_of_its_own() {
    for name in [Tab::title, Tab::id] {
        let names: Vec<&str> = sources(Shown::default())
            .iter()
            .map(|s| name(s.tab))
            .collect();
        for (i, name) in names.iter().enumerate() {
            assert!(!name.is_empty() && !names[..i].contains(name), "{name:?}");
        }
    }
}
