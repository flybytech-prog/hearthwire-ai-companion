//! The backup rules against 1.x's own answers (`tests/data/backup_rules_1x.json`: the
//! cases of tests/test_settingsbackup.py, which 1.x keeps equal to ChatSites.js, and every
//! fourth address of its fuzz), plus the caps and the new key.

use super::*;

fn golden() -> J {
    let text = include_bytes!("../tests/data/backup_rules_1x.json");
    json::parse(text, 8, Repeats::Refuse).unwrap()
}

fn rows<'a>(g: &'a J, name: &str) -> &'a [J] {
    g.get(name).and_then(J::as_arr).unwrap()
}

fn word(row: &J, i: usize) -> &str {
    row.as_arr().unwrap()[i].as_str().unwrap()
}

fn check_all(settings: &J) -> (Vec<(String, J)>, usize) {
    validate(|k| settings.get(k), settings.as_obj().unwrap().len())
}

fn one(key: &str, value: &str) -> (Vec<(String, J)>, usize) {
    check_all(&J::obj([(key, J::str(value))]))
}

fn kept(key: &str, value: &str) -> bool {
    one(key, value) == (vec![(key.to_owned(), J::str(value))], 0)
}

#[test]
fn names_get_the_codes_of_1x() {
    let g = golden();
    for row in rows(&g, "names") {
        let others = row.as_arr().unwrap()[1].as_arr().unwrap();
        let others: Vec<&str> = others.iter().filter_map(J::as_str).collect();
        let name = word(row, 0);
        assert_eq!(
            user_site_name_error(name, &others),
            word(row, 2),
            "{name:?} {others:?}"
        );
    }
}

#[test]
fn addresses_get_the_codes_of_1x() {
    let g = golden();
    for row in rows(&g, "urls") {
        assert_eq!(
            user_site_url_error(word(row, 0)),
            word(row, 1),
            "{:?}",
            word(row, 0)
        );
    }
    for row in rows(&g, "custom") {
        let (site, url) = (word(row, 0), word(row, 1));
        assert_eq!(custom_url_error(site, url), word(row, 2), "{site} {url:?}");
    }
    // Each row counts: the fixture is the real one.
    assert!(rows(&g, "urls").len() > 2000 && rows(&g, "custom").len() > 70);
}

#[test]
fn settings_are_kept_and_dropped_as_in_1x() {
    let g = golden();
    for row in rows(&g, "settings") {
        let row = row.as_arr().unwrap();
        let (kept, dropped) = check_all(&row[0]);
        assert_eq!(J::Obj(kept).text(), row[1].text(), "{:?}", row[0]);
        assert_eq!(i64::try_from(dropped).ok(), row[2].as_int(), "{:?}", row[0]);
    }
}

#[test]
fn every_key_is_on_one_side_and_has_a_rule() {
    for (key, kind) in crate::config::CONFIG_ENTRIES {
        let (b, e) = (BACKUP_KEYS.contains(&key), EXCLUDED_KEYS.contains(&key));
        assert!(b != e, "{key}");
        // The widget's own default is a value its rule keeps.
        let default = crate::config::default_of(kind);
        assert_eq!(check(key, &default, &[]).is_some(), b, "{key}");
    }
    let all = BACKUP_KEYS.len() + EXCLUDED_KEYS.len();
    assert_eq!(all, crate::config::CONFIG_ENTRIES.len());
}

#[test]
fn the_session_bus_key_holds_known_ids_once() {
    assert!(kept("sessionBus", "") && kept("sessionBus", "antigravity"));
    for bad in [
        "claude",
        "antigravity,antigravity",
        "antigravity,",
        ",",
        " antigravity",
        "Antigravity",
        "antigravity claude",
        "all",
    ] {
        assert_eq!(one("sessionBus", bad), (vec![], 1), "{bad}");
    }
    let odd = J::obj([("sessionBus", J::Bool(true))]);
    assert_eq!(check_all(&odd), (vec![], 1));
}

fn site(i: usize, name: &str, url: &str) -> J {
    J::obj([
        ("id", J::str(format!("user-{i:08x}"))),
        ("name", J::str(name)),
        ("url", J::str(url)),
    ])
}

#[test]
fn the_caps_of_added_sites_count_like_javascript() {
    let sites = |n: usize| -> Vec<J> {
        (0..n)
            .map(|i| {
                site(
                    i,
                    &format!("Site {i}"),
                    &format!("https://s{i}.example.com/"),
                )
            })
            .collect()
    };
    assert!(kept("chatUserSites", &J::Arr(sites(200)).text()));
    assert_eq!(
        one("chatUserSites", &J::Arr(sites(201)).text()),
        (vec![], 1)
    );

    // 200 ids still fit the two lists that name them.
    let mut ids: Vec<String> = (0..200).map(|i| format!("user-{i:08x}")).collect();
    ids.push("ollama".into());
    let list = J::strs(ids).text();
    let all = J::obj([
        ("chatSites", J::str(&list)),
        ("chatUserSites", J::Str(J::Arr(sites(200)).text())),
        ("chatSiteOrder", J::str(&list)),
    ]);
    assert_eq!(check_all(&all), (all.as_obj().unwrap().to_vec(), 0));

    // The longest entries fit; an emoji counts twice at the cap.
    let tail = "a".repeat(2026);
    let longest = (0..200u32)
        .map(|i| {
            let first = char::from_u32(0x4e00 + i).unwrap();
            let name = format!("{first}{}", "\"".repeat(39));
            site(i as usize, &name, &format!("https://a.example.com/{tail}"))
        })
        .collect();
    assert!(kept("chatUserSites", &J::Arr(longest).text()));
    let emoji = format!("a{}", "\u{1f600}".repeat(19));
    let compact = J::Arr(vec![site(1, &emoji, "https://a.example.com/")]).text();
    let room = MAX_USER_SITES_UNITS - units(&compact);
    let padded = |n: usize| format!("[{}{}", " ".repeat(n), &compact[1..]);
    assert_eq!(
        one("chatUserSites", &padded(room)),
        (vec![("chatUserSites".to_owned(), J::str(&compact))], 0)
    );
    assert_eq!(one("chatUserSites", &padded(room + 1)), (vec![], 1));
}

#[test]
fn seven_long_custom_addresses_fit() {
    let head = "https://a.example.com/";
    let long = format!("{head}{}", "x".repeat(2048 - head.len()));
    let of = |first: &str| {
        let url = |i: usize| J::str(if i == 0 { first } else { &long });
        J::obj(WEB_SITES.iter().enumerate().map(|(i, s)| (s.0, url(i)))).text()
    };
    assert!(kept("chatCustomUrls", &of(&long)));
    assert_eq!(one("chatCustomUrls", &of(&format!("{long}x"))), (vec![], 1));
}
