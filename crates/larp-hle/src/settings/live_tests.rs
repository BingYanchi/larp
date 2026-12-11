use super::*;
use crate::modules::gameinput::mouse;

fn temporary(tag: &str) -> PathBuf {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("larp-live-{tag}-{}-{nonce}", std::process::id()));
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn test_state(path: PathBuf) -> State {
    State {
        path,
        file: file::File::parse(""),
        menu: menu::Menu::default(),
        opts: SETTINGS
            .iter()
            .map(|def| Opt {
                def,
                wanted: None,
                running: None,
                queued: None,
                title: None,
                env: None,
            })
            .collect(),
        manager: None,
        live: false,
        applied: false,
    }
}

#[test]
fn menu_changes_weather_and_effects_without_waiting_for_the_title_manager() {
    let dir = temporary("menu");
    let mut state = test_state(dir.join("settings.ini"));
    let weather = state
        .opts
        .iter()
        .position(|o| o.def.key == "weather_fix")
        .unwrap();
    menu::change(&mut state, weather, Some(1));
    assert!(crate::weather::on());
    assert_eq!(state.opts[weather].running, Some(1));
    assert!(state.opts[weather].queued.is_none());
    menu::change(&mut state, weather, Some(0));
    assert!(!crate::weather::on());
    menu::change(&mut state, weather, None);
    assert_eq!(crate::weather::on(), crate::weather::DEFAULT_ON);
    for (key, effect) in [
        ("vignette", crate::screenfx::Effect::Vignette),
        ("film_grain", crate::screenfx::Effect::FilmGrain),
        ("lens_flares", crate::screenfx::Effect::LensFlares),
    ] {
        let index = state.opts.iter().position(|o| o.def.key == key).unwrap();
        menu::change(&mut state, index, Some(0));
        assert!(crate::screenfx::is_off(effect));
        menu::change(&mut state, index, Some(1));
        assert!(!crate::screenfx::is_off(effect));
        menu::change(&mut state, index, None);
        assert!(!crate::screenfx::is_off(effect));
        assert!(state.opts[index].queued.is_none());
    }
    assert!(
        std::fs::read_to_string(&state.path)
            .unwrap()
            .contains("weather_fix = default")
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn vehicle_camera_menu_changes_runtime_and_the_controls_file_together() {
    let guard = mouse::isolate_store_for_test("live-camera-menu");
    let mut state = test_state(PathBuf::new());
    let index = extra::STARTS
        .iter()
        .position(|s| s.key == "vehicle_auto_center")
        .unwrap();
    for value in ["auto", "0", "1", "0", "auto", "1"] {
        let pick = extra::STARTS[index]
            .values
            .iter()
            .position(|(v, _)| *v == value)
            .unwrap();
        extra::set(&mut state, index, pick);
        assert_eq!(mouse::vehicle_auto_center_mode().ini_value(), value);
        assert_eq!(extra::current(&state, index), pick);
        assert!(
            guard
                .contents()
                .contains(&format!("vehicle_auto_center = {value}"))
        );
    }
}

#[test]
fn runtime_rows_and_hdr_ranges_are_registered() {
    for key in [
        "weather_fix",
        "vignette",
        "film_grain",
        "lens_flares",
        "hdr_paper_white",
    ] {
        let setting = SETTINGS.iter().find(|s| s.key == key).unwrap();
        assert_eq!(setting.when, When::Now, "{key}");
        assert!(!setting.target.in_block());
    }
    for key in ["hdr", "hdr_peak_nits"] {
        assert_eq!(
            SETTINGS.iter().find(|s| s.key == key).unwrap().when,
            When::Reset
        );
    }
    let defaults = file::default_text();
    for key in [
        "hdr",
        "hdr_paper_white",
        "hdr_peak_nits",
        "weather_fix",
        "vignette",
        "film_grain",
        "lens_flares",
    ] {
        assert!(
            defaults.contains(&format!("{key} = default")),
            "missing {key}"
        );
    }
}
