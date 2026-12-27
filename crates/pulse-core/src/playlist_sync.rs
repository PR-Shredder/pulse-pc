//! Playlist sync between the phone and the computer: both lists become one. With the list as the
//! last sync left it (`base`), a song or playlist missing on one side was removed there, so it goes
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
pub fn merge(base: Option<&[Value]>, a: &[Value], b: &[Value], key: fn(&Value) -> String) -> Vec<Value> {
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
        show(&merge(base, a, b, |t| text(t, "id")))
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
    fn a_song_twice_stays_once_and_two_same_names_stay_two() {
        assert_eq!(run(None, &[pl("1", "A", "ab")], &[pl("8", "A", "c"), pl("9", "A", "d")]), ["1 A: abc", "9 A: d"]);
    }
}
