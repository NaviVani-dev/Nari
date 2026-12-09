use super::{album_json, artist_json, song_json, Album, Artist, Library, Song};
use rand::seq::SliceRandom;
use rand::{RngExt, SeedableRng};
use serde_json::{json, Value};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

const SEARCH_TRACKS: usize = 1000;
const SEARCH_GROUPS: usize = 200;
const MIX_SIZE: usize = 50;
const MIX_MINIMUM: usize = 8;
const MIX_GENRES: usize = 3;
const MIX_DECADES: usize = 2;

pub fn search_key(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};
    text.nfd()
        .filter(|c| !is_combining_mark(*c))
        .collect::<String>()
        .to_lowercase()
}

pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut digits = String::new();
                    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                        digits.push(c);
                        it.next();
                    }
                    digits.trim_start_matches('0').to_owned()
                };
                let (x, y) = (take(&mut a), take(&mut b));
                let order = x.len().cmp(&y.len()).then_with(|| x.cmp(&y));
                if order != Ordering::Equal {
                    return order;
                }
            }
            (Some(x), Some(y)) => {
                let order = x.to_lowercase().cmp(y.to_lowercase());
                if order != Ordering::Equal {
                    return order;
                }
                a.next();
                b.next();
            }
        }
    }
}

enum SortValue {
    Text(String),
    Number(i64),
}

fn compare(a: &SortValue, b: &SortValue) -> Ordering {
    match (a, b) {
        (SortValue::Number(x), SortValue::Number(y)) => x.cmp(y),
        (SortValue::Text(x), SortValue::Text(y)) => natural_cmp(x, y),
        (SortValue::Number(x), SortValue::Text(y)) => natural_cmp(&x.to_string(), y),
        (SortValue::Text(x), SortValue::Number(y)) => natural_cmp(x, &y.to_string()),
    }
}

fn track_value(song: &Song, key: &str) -> SortValue {
    match key {
        "artist" => SortValue::Text(song.artist.clone()),
        "album" => SortValue::Text(song.album.clone()),
        "year" => SortValue::Number(song.year as i64),
        "duration" => SortValue::Number(song.duration),
        "date_added" => SortValue::Number(song.date_added),
        _ => SortValue::Number(0),
    }
}

fn album_value(album: &Album, key: &str) -> SortValue {
    match key {
        "artist" => SortValue::Text(album.artist.clone()),
        "year" => SortValue::Number(album.year as i64),
        "song_count" => SortValue::Number(album.songs.len() as i64),
        "duration" => SortValue::Number(album.songs.iter().map(|song| song.duration).sum()),
        "date_added" => SortValue::Number(
            album
                .songs
                .iter()
                .map(|song| song.date_added)
                .max()
                .unwrap_or(0),
        ),
        _ => SortValue::Number(0),
    }
}

fn artist_value(artist: &Artist, key: &str) -> SortValue {
    match key {
        "album_count" => SortValue::Number(artist.albums.len() as i64),
        "song_count" => SortValue::Number(artist.songs.len() as i64),
        _ => SortValue::Number(0),
    }
}

fn ordered(values: Vec<SortValue>, descending: bool) -> Vec<u32> {
    let mut order: Vec<u32> = (0..values.len() as u32).collect();
    order.sort_by(|a, b| compare(&values[*a as usize], &values[*b as usize]).then(a.cmp(b)));
    if descending {
        order.reverse();
    }
    order
}

fn seeded(salt: &str, day: &str) -> rand::rngs::StdRng {
    let mut hasher = DefaultHasher::new();
    salt.hash(&mut hasher);
    day.hash(&mut hasher);
    rand::rngs::StdRng::seed_from_u64(hasher.finish())
}

fn sample<T: Clone>(items: &[T], count: usize, random: &mut impl rand::Rng) -> Vec<T> {
    let mut picked: Vec<T> = if items.len() <= count * 4 {
        items.to_vec()
    } else {
        let mut seen = HashSet::new();
        let mut picked = Vec::with_capacity(count);
        while picked.len() < count {
            let index = random.random_range(0..items.len());
            if seen.insert(index) {
                picked.push(items[index].clone());
            }
        }
        picked
    };
    picked.shuffle(random);
    picked.truncate(count);
    picked
}

fn unique(songs: Vec<Arc<Song>>) -> Vec<Arc<Song>> {
    let mut seen = HashSet::new();
    songs
        .into_iter()
        .filter(|song| seen.insert(song.id.clone()))
        .collect()
}

fn songs_json(songs: &[Arc<Song>]) -> Value {
    Value::Array(songs.iter().map(|song| song_json(song)).collect())
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| item.as_str().map(str::to_owned))
        .collect()
}

fn decade(song: &Song) -> i32 {
    if song.year > 0 {
        song.year / 10 * 10
    } else {
        0
    }
}

fn groups<K: Clone + Eq + std::hash::Hash>(keys: impl Iterator<Item = K>) -> Vec<K> {
    let mut counts: HashMap<K, usize> = HashMap::new();
    let mut order = Vec::new();
    for key in keys {
        let count = counts.entry(key.clone()).or_insert_with(|| {
            order.push(key);
            0
        });
        *count += 1;
    }
    order.retain(|key| counts[key] >= MIX_MINIMUM);
    order.sort_by(|a, b| counts[b].cmp(&counts[a]));
    order
}

impl Library {
    fn order(&self, kind: &str, sort: &str, descending: bool) -> Option<Arc<Vec<u32>>> {
        if sort.is_empty() && !descending {
            return None;
        }
        let name = format!("{kind}\0{sort}\0{descending}");
        if let Some(found) = self.orders.lock().unwrap().get(&name) {
            return Some(found.clone());
        }
        let snapshot = self.snapshot.read().unwrap();
        let values: Vec<SortValue> = match kind {
            "tracks" => snapshot
                .songs
                .iter()
                .map(|song| track_value(song, sort))
                .collect(),
            "albums" => snapshot
                .albums
                .iter()
                .map(|album| album_value(album, sort))
                .collect(),
            _ => snapshot
                .artists
                .iter()
                .map(|artist| artist_value(artist, sort))
                .collect(),
        };
        drop(snapshot);
        let order = Arc::new(ordered(values, descending));
        self.orders.lock().unwrap().insert(name, order.clone());
        Some(order)
    }

    pub fn page_json(
        &self,
        kind: &str,
        offset: usize,
        limit: usize,
        sort: &str,
        descending: bool,
    ) -> String {
        let order = self.order(kind, sort, descending);
        let snapshot = self.snapshot.read().unwrap();
        let total = match kind {
            "tracks" => snapshot.songs.len(),
            "albums" => snapshot.albums.len(),
            "artists" => snapshot.artists.len(),
            _ => 0,
        };
        let end = offset.saturating_add(limit).min(total);
        let items: Vec<Value> = (offset.min(end)..end)
            .map(|position| {
                order
                    .as_ref()
                    .map_or(position, |order| order[position] as usize)
            })
            .map(|index| match kind {
                "tracks" => song_json(&snapshot.songs[index]),
                "albums" => album_json(&snapshot.albums[index], false),
                _ => artist_json(&snapshot.artists[index], false),
            })
            .collect();
        json!({"items": items, "more": end < total, "total": total}).to_string()
    }

    fn search_keys(&self) -> Arc<Vec<String>> {
        let mut keys = self.search_keys.lock().unwrap();
        if let Some(found) = keys.as_ref() {
            return found.clone();
        }
        let built: Arc<Vec<String>> = Arc::new(
            self.snapshot
                .read()
                .unwrap()
                .songs
                .iter()
                .map(|song| {
                    search_key(&format!(
                        "{}\u{1}{}\u{1}{}\u{1}{}\u{1}{}",
                        song.title,
                        song.artist,
                        song.album,
                        song.genres.join(" "),
                        song.year
                    ))
                })
                .collect(),
        );
        *keys = Some(built.clone());
        built
    }

    pub fn search_json(&self, query: &str, filters: &Value) -> String {
        let text = search_key(query);
        let wanted: Vec<(String, String)> = filters
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(key, _)| key.as_str() != "playlist_ids")
            .map(|(key, value)| (key.clone(), search_key(value.as_str().unwrap_or_default())))
            .collect();
        let in_playlist: Option<HashSet<String>> = filters
            .get("playlist_ids")
            .map(|ids| strings(ids).into_iter().collect());
        let keys = self.search_keys();
        let snapshot = self.snapshot.read().unwrap();
        let mut ranked: [Vec<usize>; 3] = Default::default();
        for (index, key) in keys.iter().enumerate().take(snapshot.songs.len()) {
            let mut fields = [""; 5];
            for (slot, part) in fields.iter_mut().zip(key.split('\u{1}')) {
                *slot = part;
            }
            let field = |name: &str| match name {
                "title" => fields[0],
                "artist" => fields[1],
                "album" => fields[2],
                "genre" => fields[3],
                "date" => fields[4],
                _ => "",
            };
            let passes = wanted.iter().all(|(key, value)| match key.as_str() {
                "playlist" => in_playlist
                    .as_ref()
                    .is_some_and(|ids| ids.contains(&snapshot.songs[index].id)),
                "date" => {
                    let bounds: Vec<i64> = value
                        .split('-')
                        .filter(|part| !part.is_empty())
                        .map(|part| part.trim().parse().unwrap_or(0))
                        .collect();
                    if bounds.len() == 2 {
                        let year: i64 = field("date").parse().unwrap_or(0);
                        year >= bounds[0] && year <= bounds[1]
                    } else {
                        field("date").starts_with(value.as_str())
                    }
                }
                other => field(other).contains(value.as_str()),
            });
            if !passes {
                continue;
            }
            let rank = if text.is_empty() {
                Some(0)
            } else {
                (0..3).find(|order| fields[*order].contains(&text))
            };
            if let Some(rank) = rank {
                if ranked[rank].len() < SEARCH_TRACKS {
                    ranked[rank].push(index);
                }
            }
        }
        let tracks: Vec<Value> = ranked
            .iter()
            .flatten()
            .take(SEARCH_TRACKS)
            .map(|index| song_json(&snapshot.songs[*index]))
            .collect();
        let wanted_of = |name: &str| {
            wanted
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        };
        let mut albums = Vec::new();
        let mut artists = Vec::new();
        if wanted
            .iter()
            .all(|(key, _)| key == "album" || key == "artist")
        {
            let album_name = wanted_of("album").unwrap_or_else(|| text.clone());
            let artist_filter = wanted_of("artist").unwrap_or_default();
            albums = snapshot
                .albums
                .iter()
                .filter(|album| {
                    let (title, artist) = (search_key(&album.title), search_key(&album.artist));
                    if wanted.is_empty() {
                        title.contains(&text) || artist.contains(&text)
                    } else {
                        title.contains(&album_name) && artist.contains(&artist_filter)
                    }
                })
                .take(SEARCH_GROUPS)
                .map(|album| album_json(album, false))
                .collect();
            if wanted_of("album").is_none() {
                let artist_name = wanted_of("artist").unwrap_or_else(|| text.clone());
                artists = snapshot
                    .artists
                    .iter()
                    .filter(|artist| search_key(&artist.name).contains(&artist_name))
                    .take(SEARCH_GROUPS)
                    .map(|artist| artist_json(artist, false))
                    .collect();
            }
        }
        json!({"tracks": tracks, "albums": albums, "artists": artists}).to_string()
    }

    pub fn genres_json(&self) -> String {
        let snapshot = self.snapshot.read().unwrap();
        let mut counts: HashMap<&str, usize> = HashMap::new();
        let mut order = Vec::new();
        for song in &snapshot.songs {
            for genre in &song.genres {
                let name = genre.trim();
                if name.is_empty() {
                    continue;
                }
                let count = counts.entry(name).or_insert_with(|| {
                    order.push(name);
                    0
                });
                *count += 1;
            }
        }
        order.sort_by(|a, b| counts[b].cmp(&counts[a]));
        json!(order).to_string()
    }

    pub fn sample_json(&self, kind: &str, count: usize) -> String {
        let snapshot = self.snapshot.read().unwrap();
        let mut random = rand::rng();
        let items: Vec<Value> = match kind {
            "tracks" => sample(&snapshot.songs, count, &mut random)
                .iter()
                .map(|song| song_json(song))
                .collect(),
            "albums" => sample(&snapshot.albums, count, &mut random)
                .iter()
                .map(|album| album_json(album, false))
                .collect(),
            _ => sample(&snapshot.artists, count, &mut random)
                .iter()
                .map(|artist| artist_json(artist, false))
                .collect(),
        };
        Value::Array(items).to_string()
    }

    pub fn recent_albums_json(&self, limit: usize) -> String {
        let snapshot = self.snapshot.read().unwrap();
        let mut dated: Vec<(i64, usize)> = snapshot
            .albums
            .iter()
            .enumerate()
            .map(|(index, album)| {
                (
                    album
                        .songs
                        .iter()
                        .map(|song| song.date_added)
                        .max()
                        .unwrap_or(0),
                    index,
                )
            })
            .filter(|(date, _)| *date > 0)
            .collect();
        dated.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        Value::Array(
            dated
                .iter()
                .take(limit)
                .map(|(_, index)| album_json(&snapshot.albums[*index], false))
                .collect(),
        )
        .to_string()
    }

    pub fn radio_json(&self, kind: &str, id: &str, size: usize, artist_share: usize) -> String {
        let snapshot = self.snapshot.read().unwrap();
        let track = (kind == "track")
            .then(|| snapshot.songs_by_id.get(id).cloned())
            .flatten();
        let artist_id = match &track {
            Some(song) => song.artist_id.clone(),
            None if kind == "artist" => id.to_owned(),
            None => return "null".into(),
        };
        let mut random = rand::rng();
        let by_artist: Vec<Arc<Song>> = snapshot
            .artists_by_id
            .get(&artist_id)
            .map(|artist| artist.songs.clone())
            .unwrap_or_default();
        let genres: HashSet<&str> = match &track {
            Some(song) => song.genres.iter().map(String::as_str).collect(),
            None => by_artist
                .iter()
                .flat_map(|song| song.genres.iter().map(String::as_str))
                .collect(),
        };
        let related: Vec<Arc<Song>> = if genres.is_empty() {
            Vec::new()
        } else {
            snapshot
                .songs
                .iter()
                .filter(|song| {
                    song.artist_id != artist_id
                        && song
                            .genres
                            .iter()
                            .any(|genre| genres.contains(genre.as_str()))
                })
                .cloned()
                .collect()
        };
        let mut mixed = sample(&by_artist, artist_share, &mut random);
        mixed.extend(sample(&related, size, &mut random));
        mixed.shuffle(&mut random);
        mixed.truncate(size);
        songs_json(&mixed).to_string()
    }

    pub fn mixes_json(&self, input: &Value, mix_id: &str) -> String {
        let snapshot = self.snapshot.read().unwrap();
        let library = &snapshot.songs;
        let day = input["day"].as_str().unwrap_or_default();
        let known = |key: &str| -> Vec<Arc<Song>> {
            strings(&input[key])
                .iter()
                .filter_map(|id| snapshot.songs_by_id.get(id).cloned())
                .collect()
        };
        let played = known("top");
        let liked = known("liked");
        let heard: HashSet<String> = strings(&input["heard"]).into_iter().collect();
        let mut mixes: Vec<(String, String, String, Vec<Arc<Song>>)> = Vec::new();
        let mut add = |id: String, name: String, description: String, found: Vec<Arc<Song>>| {
            if found.len() >= MIX_MINIMUM {
                mixes.push((
                    id,
                    name,
                    description,
                    found.into_iter().take(MIX_SIZE).collect(),
                ));
            }
        };
        let shuffled = |salt: &str, songs: &[Arc<Song>], count: usize| {
            sample(songs, count, &mut seeded(salt, day))
        };
        let familiar = unique(liked.iter().chain(played.iter()).cloned().collect());
        let mut daily = shuffled("daily", &familiar, MIX_SIZE / 2);
        daily.extend(shuffled("daily_new", library, MIX_SIZE));
        let daily = unique(daily).into_iter().take(MIX_SIZE).collect::<Vec<_>>();
        add(
            "daily".into(),
            "Daily Mix".into(),
            "Your favorites mixed with new finds".into(),
            shuffled("daily_order", &daily, MIX_SIZE),
        );
        add(
            "repeat".into(),
            "On Repeat".into(),
            "The songs you can't stop playing".into(),
            played.clone(),
        );
        let unheard: Vec<Arc<Song>> = library
            .iter()
            .filter(|song| !heard.contains(&song.id))
            .cloned()
            .collect();
        add(
            "discovery".into(),
            "Discovery".into(),
            "Songs you haven't played yet".into(),
            shuffled("discovery", &unheard, MIX_SIZE),
        );
        add(
            "favorites".into(),
            "Favorites Mix".into(),
            "Built from your liked songs".into(),
            shuffled("favorites", &liked, MIX_SIZE),
        );
        for artist in input["artists"].as_array().into_iter().flatten() {
            let artist_id = artist["id"].as_str().unwrap_or_default();
            let name = artist["name"].as_str().unwrap_or_default();
            let own: Vec<Arc<Song>> = library
                .iter()
                .filter(|song| song.artist_id == artist_id)
                .cloned()
                .collect();
            let own_ids: HashSet<&str> = own.iter().map(|song| song.id.as_str()).collect();
            let genres: HashSet<&str> = own
                .iter()
                .flat_map(|song| song.genres.iter().map(String::as_str))
                .collect();
            let mut pool = own.clone();
            pool.extend(
                library
                    .iter()
                    .filter(|song| {
                        !own_ids.contains(song.id.as_str())
                            && song
                                .genres
                                .iter()
                                .any(|genre| genres.contains(genre.as_str()))
                    })
                    .cloned(),
            );
            let salt = format!("artist:{artist_id}");
            add(
                salt.clone(),
                format!("{name} Mix"),
                format!("{name} and more like it"),
                shuffled(&salt, &pool, MIX_SIZE),
            );
        }
        let genres = groups(library.iter().flat_map(|song| {
            song.genres
                .iter()
                .map(String::as_str)
                .filter(|genre| !genre.is_empty())
        }));
        for genre in genres.into_iter().take(MIX_GENRES) {
            let found: Vec<Arc<Song>> = library
                .iter()
                .filter(|song| song.genres.iter().any(|name| name == genre))
                .cloned()
                .collect();
            let salt = format!("genre:{genre}");
            add(
                salt.clone(),
                format!("{genre} Mix"),
                format!("The best {genre} in your library"),
                shuffled(&salt, &found, MIX_SIZE),
            );
        }
        for period in groups(
            library
                .iter()
                .map(|song| decade(song))
                .filter(|period| *period > 0),
        )
        .into_iter()
        .take(MIX_DECADES)
        {
            let found: Vec<Arc<Song>> = library
                .iter()
                .filter(|song| decade(song) == period)
                .cloned()
                .collect();
            let salt = format!("decade:{period}");
            add(
                salt.clone(),
                format!("{period}s Mix"),
                format!("Your music from the {period}s"),
                shuffled(&salt, &found, MIX_SIZE),
            );
        }
        if !mix_id.is_empty() {
            return mixes
                .iter()
                .find(|mix| mix.0 == mix_id)
                .map(|mix| songs_json(&mix.3))
                .unwrap_or_else(|| json!([]))
                .to_string();
        }
        Value::Array(
            mixes
                .iter()
                .map(|(id, name, description, _)| json!({"id": id, "name": name, "description": description}))
                .collect(),
        )
        .to_string()
    }

    pub fn folder_json(&self, folder_id: &str) -> String {
        let snapshot = self.snapshot.read().unwrap();
        let dir_of = |song: &Song| {
            let path = song.path.replace('\\', "/");
            path.rsplit_once('/')
                .map(|(dir, _)| dir.to_owned())
                .unwrap_or_default()
        };
        let base = if !folder_id.is_empty() {
            folder_id.to_owned()
        } else {
            let mut common: Option<Vec<String>> = None;
            for song in &snapshot.songs {
                let dir = dir_of(song);
                let parts: Vec<&str> = dir.split('/').collect();
                common = Some(match common {
                    None => parts.iter().map(|part| (*part).to_owned()).collect(),
                    Some(mut kept) => {
                        let length = kept.iter().zip(&parts).take_while(|(a, b)| a == b).count();
                        kept.truncate(length);
                        kept
                    }
                });
            }
            common.unwrap_or_default().join("/")
        };
        let mut folders: HashMap<String, String> = HashMap::new();
        let mut here = Vec::new();
        for song in &snapshot.songs {
            let dir = dir_of(song);
            let prefix = if !base.is_empty() || dir.starts_with('/') {
                format!("{base}/")
            } else {
                String::new()
            };
            if dir == base {
                here.push(song_json(song));
            } else if let Some(rest) = dir.strip_prefix(&prefix) {
                let name = rest.split('/').next().unwrap_or_default().to_owned();
                folders.insert(format!("{prefix}{name}"), name);
            }
        }
        let mut ids: Vec<(String, String)> = folders.into_iter().collect();
        ids.sort_by(|a, b| natural_cmp(&a.1, &b.1));
        json!({
            "folders": ids.iter().map(|(id, name)| json!({"id": id, "name": name})).collect::<Vec<_>>(),
            "tracks": here,
        })
        .to_string()
    }

    pub fn text_sample(&self) -> String {
        let snapshot = self.snapshot.read().unwrap();
        let mut ascii = [false; 128];
        let mut seen: HashSet<char> = HashSet::new();
        for song in &snapshot.songs {
            for text in [&song.title, &song.artist, &song.album] {
                if text.is_ascii() {
                    for byte in text.bytes() {
                        ascii[byte as usize] = true;
                    }
                } else {
                    seen.extend(text.chars().filter(|c| !c.is_ascii()));
                    text.bytes()
                        .filter(u8::is_ascii)
                        .for_each(|byte| ascii[byte as usize] = true);
                }
            }
        }
        (0u8..128)
            .filter(|byte| ascii[*byte as usize])
            .map(char::from)
            .chain(seen)
            .filter(|c| !c.is_control())
            .collect()
    }

    pub fn songs_by_uri_json(&self, uris: &[String]) -> String {
        let wanted: HashSet<&str> = uris.iter().map(String::as_str).collect();
        let snapshot = self.snapshot.read().unwrap();
        Value::Array(
            snapshot
                .songs
                .iter()
                .filter(|song| wanted.contains(song.uri.as_str()))
                .map(|song| song_json(song))
                .collect(),
        )
        .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_natural_order() {
        assert_eq!(search_key("Beyoncé ÁBC"), "beyonce abc");
        assert_eq!(natural_cmp("Track 2", "track 10"), Ordering::Less);
        assert_eq!(natural_cmp("b", "A"), Ordering::Greater);
        assert_eq!(
            ordered(
                vec![
                    SortValue::Number(3),
                    SortValue::Number(1),
                    SortValue::Number(3)
                ],
                true
            ),
            vec![2, 0, 1]
        );
    }
}
