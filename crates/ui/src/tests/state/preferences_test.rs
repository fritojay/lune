use super::*;

#[test]
fn the_default_and_every_connected_device_can_be_chosen_and_a_saved_one_stays_listed() {
    let devices = [
        OutputDevice {
            id: "alsa:usb".to_owned(),
            name: "USB DAC".to_owned(),
        },
        OutputDevice {
            id: "alsa:hdmi".to_owned(),
            name: "HDMI".to_owned(),
        },
    ];
    let ids = |choices: &[(Option<String>, String)]| -> Vec<Option<String>> {
        choices.iter().map(|(id, _)| id.clone()).collect()
    };
    let connected = vec![
        None,
        Some("alsa:usb".to_owned()),
        Some("alsa:hdmi".to_owned()),
    ];
    for (saved, listed, chosen) in [
        (None, connected.clone(), 0),
        (Some("alsa:hdmi"), connected.clone(), 2),
        (
            Some("alsa:gone"),
            [connected.clone(), vec![Some("alsa:gone".to_owned())]].concat(),
            3,
        ),
    ] {
        let (choices, index) = device_choices(&devices, saved);
        assert_eq!(ids(&choices), listed, "{saved:?}");
        assert_eq!(index, chosen, "{saved:?}");
    }
    let (choices, index) = device_choices(&[], None);
    assert_eq!((ids(&choices), index), (vec![None], 0));
}

#[test]
fn fonts_are_listed_by_name_without_hidden_ones_and_a_saved_one_stays_listed() {
    let names = ["Zilla", ".SystemUIFont", "arial", "Noto Sans"];
    let installed = installed_fonts(names.map(str::to_owned).to_vec());
    assert_eq!(installed, ["arial", "Noto Sans", "Zilla"]);
    let all = ["System Default", "arial", "Noto Sans", "Zilla"];
    let with_missing = [&all[..], &["Gone (not installed)"]].concat();
    for (saved, listed, chosen) in [
        (None, &all[..], 0),
        (Some("Noto Sans"), &all[..], 2),
        (Some("Gone"), &with_missing[..], 4),
    ] {
        let (choices, index) = font_choices(&installed, saved);
        let labels: Vec<_> = choices.iter().map(|(_, label)| label).collect();
        assert_eq!(labels, listed, "{saved:?}");
        assert_eq!(index, chosen, "{saved:?}");
        assert_eq!(choices[index].0.as_deref(), saved);
        assert_eq!(choices[index].1, font_label(&installed, saved));
    }
}

#[test]
fn the_log_or_why_it_cannot_be_shown() {
    assert_eq!(log_or_error(Some(Ok("logged".to_owned()))), "logged");
    let failed = log_or_error(Some(Err(std::io::Error::other("access denied"))));
    assert!(failed.contains("access denied"), "{failed}");
    assert_eq!(log_or_error(None), "This run has no log file.");
}
