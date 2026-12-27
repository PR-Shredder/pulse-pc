//! Sync between the phone and the computer: playlists, favorites, history, listening time and theme
//! of both become one. With everything as the last sync left it (`base`), a song or playlist missing on one side was removed there, so it goes
//! on the other too; without it (the first sync) nothing is ever removed.
use crate::js;
use serde_json::{Value, json};

fn text(p: &Value, k: &str) -> String {
    js::str_or_empty(p.get(k))
}

fn name_key(p: &Value) -> String {
    text(p, "name").trim().to_lowercase()
}

fn by_id<'a>(list: &'a [Value], id: &str) -> Option<&'a Value> {
    list.iter().find(|p| text(p, "id") == id)
}

/// Two lists of keys, merged: in the order of whichever side changed it since `base` (`a` when
/// both did), what only the other side has at the end.
fn merge_keys(base: Option<&[String]>, a: &[String], b: &[String]) -> Vec<String> {
    let kept = |k: &String| (a.contains(k) && b.contains(k)) || base.is_none_or(|o| !o.contains(k));
    let (first, second) = if base == Some(a) { (b, a) } else { (a, b) };
    let mut out: Vec<String> = first.iter().filter(|k| kept(k)).cloned().collect();
    out.extend(second.iter().filter(|k| kept(k) && !first.contains(k)).cloned());
    out
}

/// `a` (the computer's) and `b` (the phone's) playlists as one list; `key` tells songs apart.
pub fn merge(base: Option<&[Value]>, a: &[Value], b: &[Value], key: &dyn Fn(&Value) -> String) -> Vec<Value> {
    // the same playlist made on both sides (same name, no common past) is one playlist
    let mut b = b.to_vec();
    for i in 0..b.len() {
        let id = text(&b[i], "id");
        if by_id(a, &id).is_some() || base.is_some_and(|o| by_id(o, &id).is_some()) {
            continue;
        }
        let twin = a.iter().find(|p| name_key(p) == name_key(&b[i]) && by_id(&b, &text(p, "id")).is_none() && base.is_none_or(|o| by_id(o, &text(p, "id")).is_none()));
        if let Some(t) = twin {
            b[i]["id"] = json!(text(t, "id"));
        }
    }
    let ids = |l: &[Value]| -> Vec<String> { l.iter().map(|p| text(p, "id")).collect() };
    let songs = |p: &Value| -> Vec<String> { js::list(p.get("tracks")).iter().map(key).collect() };
    let same = |x: &Value, y: &Value| text(x, "name") == text(y, "name") && text(x, "description") == text(y, "description") && songs(x) == songs(y);
    let mut order = merge_keys(base.map(ids).as_deref(), &ids(a), &ids(&b));
    // deleted on one side but changed on the other since: it stays
    for p in a.iter().chain(&b) {
        let id = text(p, "id");
        if !order.contains(&id) && base.and_then(|o| by_id(o, &id)).is_some_and(|o| !same(o, p)) {
            order.push(id);
        }
    }
    order
        .iter()
        .filter_map(|id| match (by_id(a, id), by_id(&b, id)) {
            (Some(x), Some(y)) => {
                let old = base.and_then(|o| by_id(o, id));
                let mut p = x.clone();
                for k in ["name", "description"] {
                    let (mine, theirs) = (text(x, k), text(y, k));
                    let take = match old {
                        Some(o) => mine == text(o, k),
                        None => mine.is_empty(),
                    };
                    if take && mine != theirs {
                        p[k] = json!(theirs);
                    }
                }
                let keys = merge_keys(old.map(songs).as_deref(), &songs(x), &songs(y));
                let all: Vec<&Value> = js::list(x.get("tracks")).iter().chain(js::list(y.get("tracks"))).collect();
                p["tracks"] = keys.iter().filter_map(|k| all.iter().find(|t| key(t) == *k).map(|t| (*t).clone())).collect();
                Some(p)
            }
            (x, y) => x.or(y).cloned(),
        })
        .collect()
}

fn played_at(t: &Value) -> f64 {
    js::num_or_zero(t.get("playedAt"))
}

/// History, newest first, each song once.
pub fn sort_history(mut h: Vec<Value>, key: &dyn Fn(&Value) -> String) -> Vec<Value> {
    h.sort_by(|x, y| played_at(y).total_cmp(&played_at(x)));
    let mut seen = std::collections::HashSet::new();
    h.retain(|t| seen.insert(key(t)));
    h
}

/// Seconds listened ({"days": {day: {song id: seconds}}, "songs": {song id: the song}}): what each
/// side added since `base` counts.
fn merge_listened(base: Option<&Value>, a: &Value, b: &Value) -> Value {
    let mut out = json!({ "days": {}, "songs": {} });
    for v in [b, a] {
        for (id, t) in v["songs"].as_object().into_iter().flatten() {
            out["songs"][id] = t.clone();
        }
        for (day, songs) in v["days"].as_object().into_iter().flatten() {
            for id in songs.as_object().into_iter().flatten().map(|(id, _)| id) {
                let at = |v: &Value| v["days"][day][id].as_f64().unwrap_or(0.0);
                let secs = match base {
                    Some(o) => (at(a) + at(b) - at(o)).max(0.0),
                    // the same to the second: one device's backup was restored on the other
                    None if at(a) == at(b) => at(a),
                    None => at(a) + at(b),
                };
                out["days"][day][id] = json!(secs);
            }
        }
    }
    out
}

/// {setting: value or null}: the side that changed it since `base`; when that doesn't tell, `b` if
/// `b_wins`, else `a`.
fn merge_theme(base: Option<&Value>, a: &Value, b: &Value, b_wins: bool) -> Value {
    let mut out = a.clone();
    for (k, y) in b.as_object().into_iter().flatten() {
        let x = &a[k];
        let take = match base.map(|o| &o[k]) {
            Some(o) if x == o => true,
            Some(o) if y == o => false,
            _ => b_wins,
        };
        if take {
            out[k] = y.clone();
        }
    }
    out
}

/// Two libraries ({"playlists", "favorites", "history", "listened", "theme", "resume"}) as one. A part
/// only one side sends (switched off on the other, or an older Pulse) is left out.
pub fn merge_library(base: Option<&Value>, a: &Value, b: &Value, b_theme: bool, key: &dyn Fn(&Value) -> String) -> Value {
    let mut out = json!({});
    for part in ["playlists", "favorites", "history", "listened", "theme", "resume"] {
        let (Some(x), Some(y)) = (a.get(part), b.get(part)) else { continue };
        let old = base.and_then(|o| o.get(part));
        // favorites and history: as one playlist each
        let songs = |key: &dyn Fn(&Value) -> String| {
            let one = |v: &Value| vec![json!({ "id": part, "tracks": v })];
            let m = merge(old.map(one).as_deref(), &one(x), &one(y), key);
            m.first().map(|p| js::list(p.get("tracks")).to_vec()).unwrap_or_default()
        };
        out[part] = match part {
            "playlists" => json!(merge(old.map(|o| js::list(Some(o)).to_vec()).as_deref(), js::list(Some(x)), js::list(Some(y)), key)),
            "favorites" => json!(songs(key)),
            // by when it was played too: a song played again isn't the one the other side removed
            "history" => json!(sort_history(songs(&|t| format!("{}@{}", key(t), played_at(t))), key)),
            "listened" => merge_listened(old, x, y),
            // continue listening: whoever played last ("at"), and then got further
            "resume" => {
                let n = |v: &Value, k: &str| js::num_or_zero(v.get(k));
                let newer = n(x, "at").total_cmp(&n(y, "at")).then(n(x, "position").total_cmp(&n(y, "position"))).is_ge();
                (if newer { x } else { y }).clone()
            }
            _ => merge_theme(old, x, y, b_theme),
        };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pl(id: &str, name: &str, songs: &str) -> Value {
        json!({ "id": id, "name": name, "tracks": songs.chars().map(|c| json!({ "id": c.to_string() })).collect::<Vec<_>>() })
    }
    fn show(l: &[Value]) -> Vec<String> {
        l.iter()
            .map(|p| format!("{} {}: {}", text(p, "id"), text(p, "name"), js::list(p.get("tracks")).iter().map(|t| text(t, "id")).collect::<String>()))
            .collect()
    }
    fn run(base: Option<&[Value]>, a: &[Value], b: &[Value]) -> Vec<String> {
        show(&merge(base, a, b, &|t| text(t, "id")))
    }

    #[test]
    fn the_first_sync_removes_nothing() {
        let a = [pl("1", "Chill", "abc"), pl("2", "Gym", "x")];
        let b = [pl("9", "chill ", "bd"), pl("8", "Phone", "y")];
        assert_eq!(run(None, &a, &b), ["1 Chill: abcd", "2 Gym: x", "8 Phone: y"]);
        assert_eq!(run(None, &a, &[]), show(&a));
        assert_eq!(run(None, &[], &b), show(&b));
    }

    #[test]
    fn later_syncs_carry_every_change() {
        let base = [pl("1", "Chill", "abc"), pl("2", "Gym", "x"), pl("3", "Old", "z")];
        // the computer added d to Chill and deleted Old; the phone took a out, renamed Gym, made New
        let a = [pl("1", "Chill", "abcd"), pl("2", "Gym", "x")];
        let b = [pl("1", "Chill", "bc"), pl("2", "Workout", "x"), pl("3", "Old", "z"), pl("4", "New", "n")];
        assert_eq!(run(Some(&base), &a, &b), ["1 Chill: bcd", "2 Workout: x", "4 New: n"]);
        // a new order on the phone is taken over
        let b = [pl("2", "Gym", "x"), pl("1", "Chill", "cab"), pl("3", "Old", "z")];
        assert_eq!(run(Some(&base), &base, &b), show(&b));
        // nothing changed: nothing changes
        assert_eq!(run(Some(&base), &base, &base), show(&base));
    }

    #[test]
    fn a_playlist_changed_on_one_side_survives_the_others_delete() {
        let base = [pl("1", "Chill", "ab")];
        assert_eq!(run(Some(&base), &[], &[pl("1", "Chill", "abc")]), ["1 Chill: abc"]);
        assert!(run(Some(&base), &[], &base).is_empty());
    }

    #[test]
    fn the_whole_library() {
        let key = |t: &Value| text(t, "id");
        let lib = |favs: &str, hist: &[(&str, u32)], secs: Value, accent: Value| {
            json!({
                "favorites": pl("", "", favs)["tracks"],
                "history": hist.iter().map(|(id, at)| json!({ "id": id, "playedAt": at })).collect::<Vec<_>>(),
                "listened": { "days": { "5": secs }, "songs": {} },
                "theme": { "accent": accent },
            })
        };
        let hist = |v: &Value| js::list(v.get("history")).iter().map(|t| format!("{}{}", text(t, "id"), t["playedAt"])).collect::<Vec<_>>();
        let a = lib("ab", &[("a", 3), ("b", 1)], json!({ "a": 60.0, "s": 5.0 }), json!("red"));
        let b = lib("bc", &[("b", 2)], json!({ "a": 30.0, "b": 10.0, "s": 5.0 }), json!(null));
        let m = merge_library(None, &a, &b, false, &key);
        assert_eq!(m["favorites"], pl("", "", "abc")["tracks"]);
        assert_eq!(hist(&m), ["a3", "b2"]);
        assert_eq!(m["listened"]["days"]["5"], json!({ "a": 90.0, "b": 10.0, "s": 5.0 }));
        assert_eq!(m["theme"]["accent"], "red");
        assert_eq!(merge_library(None, &a, &b, true, &key)["theme"]["accent"], json!(null), "the other side's theme");

        // then: a unlikes b, clears its history and listens 20 s; b plays b again and picks blue
        let mut a2 = m.clone();
        a2["favorites"] = pl("", "", "ac")["tracks"].clone();
        a2["history"] = json!([]);
        a2["listened"]["days"]["5"]["a"] = json!(110.0);
        let mut b2 = m.clone();
        b2["history"] = json!([{ "id": "b", "playedAt": 9 }, { "id": "a", "playedAt": 3 }]);
        b2["listened"]["days"]["6"] = json!({ "b": 7.0 });
        b2["theme"]["accent"] = json!("blue");
        let n = merge_library(Some(&m), &a2, &b2, false, &key);
        assert_eq!(n["favorites"], pl("", "", "ac")["tracks"]);
        assert_eq!(hist(&n), ["b9"]);
        assert_eq!(n["listened"]["days"], json!({ "5": { "a": 110.0, "b": 10.0, "s": 5.0 }, "6": { "b": 7.0 } }));
        assert_eq!(n["theme"]["accent"], "blue");
        assert_eq!(merge_library(Some(&n), &n, &n, false, &key), n, "nothing changed: nothing changes");
        let at = |at: u32, pos: u32| json!({ "resume": { "at": at, "position": pos } });
        assert_eq!(merge_library(None, &at(5, 10), &at(5, 90), false, &key), at(5, 90));
        assert_eq!(merge_library(None, &at(6, 0), &at(5, 90), false, &key), at(6, 0));
        // an older Pulse sends playlists only
        assert_eq!(merge_library(None, &json!({ "playlists": [], "theme": {} }), &json!({ "playlists": [] }), false, &key), json!({ "playlists": [] }));
    }

    #[test]
    fn a_song_twice_stays_once_and_two_same_names_stay_two() {
        assert_eq!(run(None, &[pl("1", "A", "ab")], &[pl("8", "A", "c"), pl("9", "A", "d")]), ["1 A: abc", "9 A: d"]);
    }
}
