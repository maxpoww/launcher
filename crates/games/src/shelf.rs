//! GAME MODE's shelves: the library as its screen shows it. Continue (what
//! was played last), All, and one shelf a store, of the games that can be
//! played here and now (installed). A store's shelf only when there are
//! games of more than one store: with one, it would be All again.

use std::collections::HashMap;

use crate::{Game, Store};

/// How many games the Continue shelf holds at most.
pub const CONTINUE_MAX: usize = 12;

/// The stores' shelves, in this order.
const STORE_ORDER: [Store; 7] = [
    Store::Steam,
    Store::Epic,
    Store::Gog,
    Store::Amazon,
    Store::Lutris,
    Store::Sideload,
    Store::App,
];

/// What a shelf holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShelfKind {
    /// What was played last, the most recent first.
    Continue,
    /// Every game that can be played, by title.
    All,
    /// One store's games, by title.
    Store(Store),
}

/// One shelf: what it is and its games, as places in the list it was
/// made from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shelf {
    pub kind: ShelfKind,
    pub games: Vec<usize>,
}

/// The shelves of `games` (a library's list, in its order).
pub fn shelves(games: &[Game]) -> Vec<Shelf> {
    let playable: Vec<usize> = (0..games.len()).filter(|&i| games[i].installed).collect();
    let mut out = Vec::new();
    let mut recent: Vec<usize> = playable
        .iter()
        .copied()
        .filter(|&i| games[i].last_played.is_some())
        .collect();
    recent.sort_by_key(|&i| std::cmp::Reverse(games[i].last_played));
    recent.truncate(CONTINUE_MAX);
    if !recent.is_empty() {
        out.push(Shelf {
            kind: ShelfKind::Continue,
            games: recent,
        });
    }
    let by_title = |mut list: Vec<usize>| {
        list.sort_by_cached_key(|&i| (games[i].title.to_lowercase(), games[i].key.clone()));
        list
    };
    if playable.is_empty() {
        return out;
    }
    out.push(Shelf {
        kind: ShelfKind::All,
        games: by_title(playable.clone()),
    });
    let stores: Vec<Store> = STORE_ORDER
        .into_iter()
        .filter(|s| playable.iter().any(|&i| games[i].store == *s))
        .collect();
    if stores.len() > 1 {
        for store in stores {
            let mine = playable
                .iter()
                .copied()
                .filter(|&i| games[i].store == store)
                .collect();
            out.push(Shelf {
                kind: ShelfKind::Store(store),
                games: by_title(mine),
            });
        }
    }
    out
}

/// Fold in when each game was last started from here (`played`: key →
/// seconds since 1970): a game keeps the later of the store's time and
/// this one. A game app has no store to remember it, so this is its only
/// record; a store's game shows up in Continue the moment it is started,
/// before its store writes its own time down. Then the list is put back in
/// the library's order.
pub fn merge_played(games: &mut Vec<Game>, played: &HashMap<String, u64>) {
    for game in games.iter_mut() {
        if let Some(&at) = played.get(&game.key) {
            game.last_played = Some(game.last_played.map_or(at, |own| own.max(at)));
        }
    }
    crate::order(games);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Art, Launch};

    fn game(key: &str, title: &str, store: Store, installed: bool, last: Option<u64>) -> Game {
        Game {
            key: key.to_owned(),
            title: title.to_owned(),
            store,
            installed,
            last_played: last,
            playtime_minutes: None,
            art: Art::default(),
            launch: Launch::App {
                exec: "x".to_owned(),
                terminal: false,
            },
            window_class: None,
        }
    }

    fn titles(games: &[Game], shelf: &Shelf) -> Vec<String> {
        shelf
            .games
            .iter()
            .map(|&i| games[i].title.clone())
            .collect()
    }

    #[test]
    fn continue_all_and_a_shelf_a_store() {
        let games = vec![
            game("steam:1", "Portal", Store::Steam, true, Some(300)),
            game("heroic:gog:2", "Celeste", Store::Gog, true, Some(500)),
            game("steam:3", "Hades", Store::Steam, true, None),
            game("steam:4", "Not here", Store::Steam, false, Some(900)),
            game("app:tux", "SuperTux", Store::App, true, None),
        ];
        let s = shelves(&games);
        let kinds: Vec<ShelfKind> = s.iter().map(|x| x.kind).collect();
        assert_eq!(
            kinds,
            [
                ShelfKind::Continue,
                ShelfKind::All,
                ShelfKind::Store(Store::Steam),
                ShelfKind::Store(Store::Gog),
                ShelfKind::Store(Store::App)
            ]
        );
        assert_eq!(
            titles(&games, &s[0]),
            ["Celeste", "Portal"],
            "the newest first, only what can be played"
        );
        assert_eq!(
            titles(&games, &s[1]),
            ["Celeste", "Hades", "Portal", "SuperTux"]
        );
        assert_eq!(titles(&games, &s[2]), ["Hades", "Portal"]);
    }

    #[test]
    fn one_store_is_no_store_shelf_and_nothing_is_no_shelf() {
        let games = vec![
            game("steam:1", "b", Store::Steam, true, None),
            game("steam:2", "A", Store::Steam, true, None),
        ];
        let s = shelves(&games);
        assert_eq!(s.len(), 1, "never played: no Continue; one store: All only");
        assert_eq!(titles(&games, &s[0]), ["A", "b"]);
        assert!(shelves(&[]).is_empty());
        assert!(shelves(&[game("steam:9", "x", Store::Steam, false, Some(1))]).is_empty());
    }

    #[test]
    fn continue_holds_a_dozen() {
        let games: Vec<Game> = (0..20)
            .map(|i| {
                game(
                    &format!("app:{i}"),
                    &format!("G{i:02}"),
                    Store::App,
                    true,
                    Some(i),
                )
            })
            .collect();
        let s = shelves(&games);
        assert_eq!(s[0].games.len(), CONTINUE_MAX);
        assert_eq!(games[s[0].games[0]].title, "G19");
    }

    #[test]
    fn a_start_from_here_counts_and_the_later_time_wins() {
        let mut games = vec![
            game("app:a", "A", Store::App, true, None),
            game("steam:1", "B", Store::Steam, true, Some(1000)),
            game("steam:2", "C", Store::Steam, true, Some(50)),
        ];
        let played: HashMap<String, u64> = [
            ("app:a".to_owned(), 700),
            ("steam:1".to_owned(), 600),
            ("steam:2".to_owned(), 80),
        ]
        .into();
        merge_played(&mut games, &played);
        let seen: Vec<(&str, Option<u64>)> = games
            .iter()
            .map(|g| (g.key.as_str(), g.last_played))
            .collect();
        assert_eq!(
            seen,
            [
                ("steam:1", Some(1000)),
                ("app:a", Some(700)),
                ("steam:2", Some(80))
            ]
        );
    }
}
