use super::*;

#[test]
fn another_game_keeps_its_own_menu_and_game_class_and_takes_only_the_device_keys_written() {
    let written = Ini::parse("[Engine.Engine]\nBaseMenu=Shell.Root\nDefaultGame=Game.Info\nRenderDevice=D3DDrv.D3DRenderDevice\n[D3DDrv.D3DRenderDevice]\nUseVSync=False\n[LevelLoadingData]\nMap=Town\n");
    let machine = machine_sections(|key| (key == "RenderDevice").then(|| "D3DDrv.D3DRenderDevice".to_owned()));
    let mut other = Ini::parse("[Engine.Engine]\nBaseMenu=Other.Root\nDefaultGame=Other.Info\nRenderDevice=Old\n[D3DDrv.D3DRenderDevice]\nUseVSync=True\nUseTripleBuffering=True\n");
    other.overlay_keys(&machine_keys(&written, &machine), |_, _| true);
    let value = |section: &str, key: &str| other.get(section, key).map(str::to_owned);
    assert_eq!([value(ENGINE_SECTION, "BaseMenu"), value(ENGINE_SECTION, "DefaultGame"), value(ENGINE_SECTION, "RenderDevice")], [Some("Other.Root".into()), Some("Other.Info".into()), Some("D3DDrv.D3DRenderDevice".into())]);
    assert_eq!([value("D3DDrv.D3DRenderDevice", "UseVSync"), value("D3DDrv.D3DRenderDevice", "UseTripleBuffering")], [Some("False".into()), Some("True".into())]);
    assert!(!other.has_section("LevelLoadingData"));
    let mut earlier = Ini::parse("[Engine.Engine]\nBaseMenu=Shell.Root\nAudioDevice=ALAudio.ALAudioSubsystem\n");
    earlier.retain_keys(shared_key);
    assert_eq!(earlier.to_text(), "[Engine.Engine]\nAudioDevice=ALAudio.ALAudioSubsystem\n\n");
}

#[derive(bevy::ecs::resource::Resource, Default)]
struct Ran {
    work: u32,
    undo: u32,
}

#[test]
fn a_feature_works_while_on_and_undoes_once_when_turned_off() {
    use bevy::ecs::prelude::ResMut;
    use bevy::ecs::schedule::IntoScheduleConfigs;
    let mut app = bevy::app::App::new();
    app.init_resource::<Ran>().add_systems(
        bevy::app::Update,
        (
            (|mut ran: ResMut<Ran>| ran.work += 1).run_if(modern_on(ModernLevel::Wounds)),
            (|mut ran: ResMut<Ran>| ran.undo += 1).run_if(modern_turned_off(ModernLevel::Wounds)),
        ),
    );
    let ran = |app: &bevy::app::App| {
        let ran = app.world().resource::<Ran>();
        (ran.work, ran.undo)
    };
    app.update();
    assert_eq!(ran(&app), (0, 0));
    app.insert_resource(with("True", ModernLevel::Wounds, "1"));
    app.update();
    app.update();
    assert_eq!(ran(&app), (2, 0));
    app.insert_resource(with("True", ModernLevel::Wounds, "0"));
    app.update();
    app.update();
    assert_eq!(ran(&app), (2, 1));
    app.insert_resource(with("False", ModernLevel::Wounds, "1"));
    app.update();
    assert_eq!(ran(&app), (2, 1));
    app.insert_resource(with("True", ModernLevel::Wounds, "1"));
    app.update();
    app.world_mut().remove_resource::<Settings>();
    app.update();
    app.update();
    assert_eq!(ran(&app), (3, 2));
}

#[test]
fn texture_quality_from_followed_settings() {
    assert_eq!(Settings::default().texture_quality(), TextureQuality::default());
    let values = [
        ("ini:Engine.Engine.ViewportManager TextureDetailWorld", "Medium"),
        ("ini:Engine.Engine.ViewportManager TextureDetailSkin", "UltraLow"),
        ("ini:Engine.Engine.ViewportManager TextureMinLOD", "2"),
        ("ini:Engine.Engine.ViewportManager TextureMaxLOD", "9"),
        ("ini:Engine.Engine.RenderDevice LevelOfAnisotropy", "4"),
        ("ini:Engine.Engine.RenderDevice UseTrilinear", "False"),
        ("ini:Engine.Engine.RenderDevice DisplayNumber", "2"),
    ];
    let settings = Settings::read(|query| values.iter().find(|&&(key, _)| key == query).map_or("", |&(_, value)| value).to_owned());
    assert_eq!(settings.texture_quality(), TextureQuality { detail: [1, 3, 0, 0, 0], min_lod: 2, max_lod: 9, anisotropy: 4, trilinear: false, detail_textures: true, detail_mip_bias: -0.5, no_fractal_anim: false });
    assert_eq!(settings.display_number(), 2);
}

#[test]
fn only_finite_detail_bias_overrides_the_shipped_value() {
    for (raw, expected) in [(" 1.25 ", 1.25), ("0", 0.0), ("-1.0", -1.0), ("", -0.5), ("bad", -0.5), ("NaN", -0.5), ("-inf", -0.5)] {
        for modern in ["True", "False"] {
            let settings = Settings::read(|key| match key {
                "ini:Engine.Engine.RenderDevice DetailTexMipBias" => raw,
                MODERN_GRAPHICS => modern,
                _ => "",
            }.to_owned());
            let quality = settings.texture_quality();
            assert_eq!(quality.detail_mip_bias, expected, "{raw} with Modern {modern}");
            assert!(quality.same_sampling(&TextureQuality { detail_mip_bias: 3.0, ..quality }));
            assert_eq!(settings.texture_mip_bias(), -0.5);
        }
    }
}

#[test]
fn only_finite_texture_bias_overrides_the_shipped_value_and_leaves_the_texture_quality() {
    assert_eq!(Settings::default().texture_mip_bias(), -0.5);
    for modern in ["True", "False"] {
        let read = |bias: &str| Settings::read(|key| match key {
            "ini:Engine.Engine.RenderDevice DefaultTexMipBias" => bias,
            "ini:Engine.Engine.RenderDevice DetailTexMipBias" => "2.5",
            MODERN_GRAPHICS => modern,
            _ => "",
        }.to_owned());
        let quality = read("").texture_quality();
        assert_eq!(quality.detail_mip_bias, 2.5);
        for (raw, expected) in [(" 1.25 ", 1.25), ("0", 0.0), ("-1.0", -1.0), ("", -0.5), ("bad", -0.5), ("NaN", -0.5), ("-inf", -0.5)] {
            let settings = read(raw);
            assert_eq!(settings.texture_mip_bias(), expected, "{raw} with Modern {modern}");
            assert_eq!(settings.texture_quality(), quality);
        }
    }
}

#[test]
fn the_driver_replaces_only_detail_biases_below_minus_one_hundred() {
    for (bias, expected) in [("-1000", 1.25), ("-100.5", 1.25), ("-100", -100.0), ("-99", -99.0), ("", -0.5)] {
        let settings = Settings::read(|key| match key {
            "ini:Engine.Engine.RenderDevice DetailTexMipBias" => bias,
            "ini:Engine.Engine.RenderDevice DefaultTexMipBias" => "1.25",
            _ => "",
        }.to_owned());
        assert_eq!(settings.texture_quality().detail_mip_bias, expected, "{bias}");
    }
}

#[test]
fn the_engine_and_its_devices_are_shared() {
    let system = Ini::parse("[Engine.Engine]\nRenderDevice=D3DDrv.D3DRenderDevice\nAudioDevice=ALAudio.ALAudioSubsystem\nViewportManager=WinDrv.WindowsClient\n");
    let machine = machine_sections(|key| system.get(ENGINE_SECTION, key).map(str::to_owned));
    assert_eq!(machine, ["engine.engine", "d3ddrv.d3drenderdevice", "d3ddrv.d3drenderdevice", "alaudio.alaudiosubsystem", "windrv.windowsclient"]);
}

#[test]
fn modern_graphics_off_unless_set() {
    assert!(!Settings::default().modern_graphics());
    let settings = Settings::read(|query| if query == MODERN_GRAPHICS { "True".to_owned() } else { String::new() });
    assert!(settings.modern_graphics());
    let settings = Settings::read(|query| if query == MODERN_GRAPHICS { "False".to_owned() } else { String::new() });
    assert!(!settings.modern_graphics());
}

fn effects(settings: &Settings) -> [bool; 2] {
    EFFECTS.map(|key| settings.modern_effect(key))
}

const EFFECTS: [&str; 2] = [MODERN_RELIEF, MODERN_SPECULAR];

#[test]
fn modern_boxes_default_on() {
    let master = |value: &str| Settings::read(|query| if query == MODERN_GRAPHICS { value.to_owned() } else { String::new() });
    assert_eq!(effects(&master("True")), [true; 2]);
    assert_eq!(effects(&Settings::default()), [false; 2]);
    assert_eq!(effects(&master("False")), [false; 2]);
    let all = |on: &str| Settings::read(|query| if query == MODERN_GRAPHICS { on.to_owned() } else { "True".to_owned() });
    assert_eq!(effects(&all("False")), [false; 2]);
    assert_eq!(effects(&all("True")), [true; 2]);
    assert_eq!([master("True").terrain_detail(), all("True").terrain_detail(), all("False").terrain_detail()], [1, 3, 1]);
    for (index, key) in EFFECTS.into_iter().enumerate() {
        let settings = Settings::read(|query| if query == key { "False".to_owned() } else { "True".to_owned() });
        let mut wanted = [true; 2];
        wanted[index] = false;
        assert_eq!(effects(&settings), wanted, "{key}");
    }
}

#[test]
fn the_specular_switch_turns_the_material_classes_on() {
    let specular = |value: &str| {
        Settings::read(|query| match query {
            MODERN_GRAPHICS => "True".to_owned(),
            MODERN_SPECULAR => value.to_owned(),
            _ => String::new(),
        })
        .material_level()
    };
    assert_eq!((specular(""), specular("True"), specular("False")), (8, 8, 0));
}

fn with(master: &str, level: ModernLevel, value: &str) -> Settings {
    Settings::read(|query| match query {
        MODERN_GRAPHICS => master.to_owned(),
        query if query == level.row().0 => value.to_owned(),
        _ => String::new(),
    })
}

#[test]
fn picture_controls_keep_retail_filters_and_native_resolution_as_the_fallback() {
    let read = |master: &str, scale: &str, filter: &str| Settings::read(|query| match query {
        MODERN_GRAPHICS => master,
        MODERN_RENDER_SCALE => scale,
        MODERN_FILTERING => filter,
        USE_TRILINEAR => "False",
        LEVEL_OF_ANISOTROPY => "2",
        _ => "",
    }.to_owned());
    let filters = |s: Settings| (s.texture_quality().anisotropy, s.texture_quality().trilinear);
    assert_eq!(filters(read("True", "", "")), (2, false));
    assert_eq!(filters(read("False", "7", "4")), (2, false));
    for (index, anisotropy) in [1, 4, 8, 16].into_iter().enumerate() {
        assert_eq!(filters(read("True", "", &(index + 1).to_string())), (anisotropy, true));
    }
    for (index, percent) in [50, 67, 75, 85, 100, 125, 150, 200].into_iter().enumerate() {
        assert_eq!(read("True", &index.to_string(), "").render_percent(), percent);
    }
    assert_eq!(read("False", "0", "4").render_percent(), 100);
    for bad in ["", "-1", "8", "True", "100", "5000"] {
        assert_eq!(read("True", bad, "").render_percent(), 100);
    }
}

#[test]
fn photo_scale_only_overrides_the_world_between_open_and_close() {
    let read = |master: &str, active: &str, photo: &str| Settings::read(|query| match query {
        MODERN_GRAPHICS => master,
        MODERN_PHOTO_ACTIVE => active,
        MODERN_RENDER_SCALE => "2",
        MODERN_PHOTO_SCALE => photo,
        _ => "",
    }.to_owned());
    for (index, percent) in [75, 100, 125, 150, 200].into_iter().enumerate() {
        let value = index.to_string();
        assert_eq!(read("True", "0", &value).render_percent(), 75);
        let opened = read("True", "1", &value);
        assert_eq!(opened.render_percent(), percent);
        assert_eq!(opened.modern_level(ModernLevel::RenderScale), 2);
        assert_eq!(read("False", "1", &value).render_percent(), 100);
    }
    for bad in ["", "-1", "5", "True", "200", "04", "+4"] {
        assert_eq!(read("True", "1", bad).render_percent(), 75);
    }
}

#[test]
fn modern_levels_read_numbers_with_the_high_preset_as_default() {
    for (index, level) in ModernLevel::ALL.into_iter().enumerate() {
        assert_eq!(index, level as usize);
        assert!(QUERIES.contains(&level.row().0));
    }
    assert_eq!(with("True", ModernLevel::PhotoFov, "99").modern_level(ModernLevel::PhotoFov), 99);
    let high = ModernLevel::ALL.map(|level| with("True", level, "").modern_level(level));
    assert_eq!(high, [3, 4, 3, 1, 2, 1, 2, 2, 0, 4, 0, 0, 8, 4, 5, 2, 0, 5, 2, 10, 1, 1, 5, 1, 1, 1, 1, 1, 0, 4, 1, 5, 5, 1, 6, 5, 0, 0, 0, 0, 0, 5, 5, 5, 2, 5, 5, 0, 4, 5, 0, 0, 1, 1, 1, 1, 3]);
    let top = ModernLevel::ALL.map(|level| with("True", level, &level.row().2.to_string()).modern_level(level));
    assert_eq!(top, [4, 5, 4, 2, 3, 2, 2, 3, 4, 7, 1, 4, 10, 10, 10, 10, 10, 10, 3, 10, 1, 1, 10, 1, 1, 2, 1, 1, 10, 10, 1, 10, 10, 1, 10, 10, 1, 1, 150, 36, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 1, 2, 1, 1, 1, 1, 4]);
    assert!(ModernLevel::ALL.iter().all(|&level| with("False", level, "1").modern_level(level) == 0));
    assert_eq!(ModernLevel::ALL.map(|level| with("False", level, "").configured_level(level)), high);
    assert_eq!(ModernLevel::ALL.map(|level| with("True", level, "").configured_level(level)), high);
    assert_eq!(ModernLevel::ALL.map(|level| Settings::default().configured_level(level)), high);
    assert_eq!(ModernLevel::ALL.map(|level| Settings::default().modern_level(level)), [0; ModernLevel::ALL.len()]);
    assert_eq!(with("True", ModernLevel::Wounds, "False").modern_level(ModernLevel::Wounds), 0);
    assert_eq!(with("True", ModernLevel::Bloom, "7").modern_level(ModernLevel::Bloom), 7);
    assert_eq!(with("True", ModernLevel::Bloom, "0").modern_level(ModernLevel::Bloom), 0);
    assert_eq!(with("True", ModernLevel::Bloom, "40").modern_level(ModernLevel::Bloom), 10);
    assert_eq!(with("True", ModernLevel::ContactShadows, "9").modern_level(ModernLevel::ContactShadows), 2);
    assert_eq!(with("True", ModernLevel::Ao, "True").modern_level(ModernLevel::Ao), 2);
    assert_eq!(with("True", ModernLevel::Ao, "False").modern_level(ModernLevel::Ao), 0);
    assert_eq!(with("True", ModernLevel::ContactShadows, "True").modern_level(ModernLevel::ContactShadows), 1);
}

#[test]
fn shadow_quality_carries_the_higher_of_the_old_sun_and_lamp_levels_until_set() {
    let quality = |quality: &str, sun: &str, lamps: &str| {
        Settings::read(|query| match query {
            MODERN_GRAPHICS => "True".to_owned(),
            MODERN_SHADOW_QUALITY => quality.to_owned(),
            MODERN_SHADOWS => sun.to_owned(),
            MODERN_LAMP_SHADOWS => lamps.to_owned(),
            _ => String::new(),
        })
        .modern_level(ModernLevel::ShadowQuality)
    };
    assert_eq!([quality("", "", ""), quality("", "1", "4"), quality("", "2", "0"), quality("", "0", "0")], [3, 4, 2, 0]);
    assert_eq!([quality("1", "4", "4"), quality("0", "4", "4"), quality("9", "", "")], [1, 0, 4]);
}

fn photo(master: &str, active: &str, row: &str, twin: &str, fov: &str) -> Settings {
    Settings::read(|query| match query {
        MODERN_GRAPHICS => master.to_owned(),
        MODERN_PHOTO_ACTIVE => active.to_owned(),
        MODERN_PHOTO_FOV => fov.to_owned(),
        query if PHOTO_TWINS.iter().any(|&(key, _)| key.row().0 == query) => row.to_owned(),
        query if PHOTO_TWINS.iter().any(|&(_, key)| key.row().0 == query) => twin.to_owned(),
        _ => String::new(),
    })
}

#[test]
fn photo_rows_answer_for_the_picture_rows_only_while_open() {
    let rows = |settings: Settings| PHOTO_TWINS.map(|(row, _)| settings.modern_level(row));
    assert_eq!(rows(photo("True", "0", "3", "7", "")), [3; 6]);
    assert_eq!(rows(photo("True", "", "3", "7", "")), [3; 6]);
    assert_eq!(rows(photo("True", "1", "3", "7", "")), [7; 6]);
    assert_eq!(rows(photo("True", "1", "3", "0", "")), [0; 6]);
    assert_eq!(rows(photo("True", "1", "3", "", "")), [3; 6]);
    assert_eq!(rows(photo("False", "1", "3", "7", "")), [0; 6]);
    let open = photo("True", "1", "3", "7", "");
    assert_eq!(PHOTO_TWINS.map(|(level, _)| open.text(level.row().0)), ["3"; 6]);
    assert_eq!(open.modern_level(ModernLevel::Ao), 2);
}

#[test]
fn photo_field_of_view_only_while_open_and_set() {
    let fov = |master: &str, active: &str, degrees: &str| photo(master, active, "", "", degrees).photo_fov();
    assert_eq!(fov("True", "0", "60"), None);
    assert_eq!(fov("True", "1", "0"), None);
    assert_eq!(fov("True", "1", ""), None);
    assert_eq!(fov("False", "1", "60"), None);
    assert_eq!(fov("True", "1", "60"), Some(60));
    assert_eq!(fov("True", "1", "3"), Some(PHOTO_FOV_LEAST));
    assert_eq!(fov("True", "1", "200"), Some(150));
}

#[test]
fn msaa_is_the_retail_setting_and_off_under_modern() {
    let msaa = |master: &str, aa: &str, retail: &str| {
        Settings::read(|query| match query {
            MODERN_GRAPHICS => master.to_owned(),
            MODERN_ANTI_ALIASING => aa.to_owned(),
            MSAA => retail.to_owned(),
            _ => String::new(),
        })
        .msaa_samples()
    };
    assert_eq!(msaa("False", "4", "8"), 8);
    assert_eq!(msaa("False", "4", "3"), 1);
    assert_eq!(msaa("True", "4", "8"), 1);
    assert_eq!(msaa("True", "3", ""), 1);
}

#[test]
fn settings_saved_as_utf8_or_as_retail_encodes_read_back() {
    let folder = std::env::temp_dir().join(format!("p2-settings-encoding-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let read = |bytes: &[u8]| {
        std::fs::write(folder.join(SETTINGS_FILE), bytes).unwrap();
        read_settings(Some(folder.clone())).get("S", "Name").map(str::to_owned)
    };
    assert_eq!(read("[S]\nName=Andr\u{e9}\n".as_bytes()).as_deref(), Some("Andr\u{e9}"));
    assert_eq!(read(&p2_package::file_bytes("[S]\nName=Andr\u{e9}\n")).as_deref(), Some("Andr\u{e9}"));
    assert_eq!(read(&p2_package::file_bytes("[S]\nName=\u{416}\n")).as_deref(), Some("\u{416}"));
}
