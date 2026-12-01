class_name LibraryMixes

const SIZE := 50
const MINIMUM := 8
const GENRES := 3
const DECADES := 2
const ARTISTS := 3

static func list(tracks: Array) -> Array:
	return build(tracks).map(func(mix: Dictionary) -> Dictionary:
		var shown := mix.duplicate()
		shown.erase("tracks")
		return shown)

static func tracks_of(mix_id: String, tracks: Array) -> Array:
	for mix: Dictionary in build(tracks):
		if mix["id"] == mix_id:
			return mix["tracks"]
	return []

static func build(tracks: Array) -> Array:
	var library := tracks.filter(func(track: Dictionary) -> bool: return not str(track.get("id", "")).is_empty())
	var by_id := {}
	for track: Dictionary in library:
		by_id[str(track["id"])] = track
	var played := _known(MediaPlayer.get_top("track", SIZE).map(func(entry: Dictionary) -> Dictionary: return entry["track"]), by_id)
	var liked := _known(MediaPlayer.get_liked("track"), by_id)
	var heard := {}
	for entry: Dictionary in MediaPlayer.get_history():
		heard[str(entry.get("id", ""))] = true
	var mixes: Array = []
	var familiar := _unique(liked + played)
	var daily := _shuffled("daily", familiar).slice(0, SIZE / 2)
	daily = _unique(daily + _shuffled("daily_new", library)).slice(0, SIZE)
	_add(mixes, "daily", "Daily Mix", "Your favorites mixed with new finds", _shuffled("daily_order", daily))
	_add(mixes, "repeat", "On Repeat", "The songs you can't stop playing", played)
	var unheard := library.filter(func(track: Dictionary) -> bool: return not heard.has(str(track["id"])))
	_add(mixes, "discovery", "Discovery", "Songs you haven't played yet", _shuffled("discovery", unheard))
	_add(mixes, "favorites", "Favorites Mix", "Built from your liked songs", _shuffled("favorites", liked))
	for artist: Dictionary in MediaPlayer.get_top("artist", ARTISTS):
		var artist_id := str(artist.get("id", ""))
		var name := str(artist.get("name", ""))
		var own := library.filter(func(track: Dictionary) -> bool: return str(track.get("artist_id", "")) == artist_id)
		_add(mixes, "artist:" + artist_id, "%s Mix" % name, "%s and more like it" % name, _shuffled("artist:" + artist_id, own + _related(own, library)))
	var genres := _groups(library, func(track: Dictionary) -> Array: return track.get("genres", []))
	for index in mini(GENRES, genres.size()):
		var genre: String = genres[index]
		var in_genre := library.filter(func(track: Dictionary) -> bool: return genre in track.get("genres", []))
		_add(mixes, "genre:" + genre, "%s Mix" % genre, "The best %s in your library" % genre, _shuffled("genre:" + genre, in_genre))
	var decades := _groups(library, func(track: Dictionary) -> Array: return [_decade(track)])
	for index in mini(DECADES, decades.size()):
		var decade: String = decades[index]
		var in_decade := library.filter(func(track: Dictionary) -> bool: return _decade(track) == decade)
		_add(mixes, "decade:" + decade, "%ss Mix" % decade, "Your music from the %ss" % decade, _shuffled("decade:" + decade, in_decade))
	return mixes

static func _add(mixes: Array, id: String, name: String, description: String, found: Array) -> void:
	if found.size() < MINIMUM:
		return
	mixes.append({"id": id, "name": name, "description": description, "tracks": found.slice(0, SIZE)})

static func _known(tracks: Array, by_id: Dictionary) -> Array:
	var found := tracks.map(func(track: Dictionary) -> Dictionary: return by_id.get(str(track.get("id", "")), {}))
	return found.filter(func(track: Dictionary) -> bool: return not track.is_empty())

static func _unique(tracks: Array) -> Array:
	var seen := {}
	var kept: Array = []
	for track: Dictionary in tracks:
		var id := str(track["id"])
		if not seen.has(id):
			seen[id] = true
			kept.append(track)
	return kept

static func _related(own: Array, library: Array) -> Array:
	var genres := {}
	for track: Dictionary in own:
		for genre: String in track.get("genres", []):
			genres[genre] = true
	var related: Array = []
	for track: Dictionary in library:
		if own.has(track):
			continue
		for genre: String in track.get("genres", []):
			if genres.has(genre):
				related.append(track)
				break
	return related

static func _decade(track: Dictionary) -> String:
	var year := int(track.get("year", 0))
	return str(year / 10 * 10) if year > 0 else ""

static func _groups(library: Array, keys: Callable) -> Array:
	var counts := {}
	for track: Dictionary in library:
		for key: String in keys.call(track):
			if not key.is_empty():
				counts[key] = int(counts.get(key, 0)) + 1
	var found := counts.keys().filter(func(key: String) -> bool: return counts[key] >= MINIMUM)
	found.sort_custom(func(a: String, b: String) -> bool: return counts[a] > counts[b])
	return found

static func _shuffled(salt: String, tracks: Array) -> Array:
	var copy := tracks.duplicate()
	var random := RandomNumberGenerator.new()
	random.seed = hash(salt + Time.get_date_string_from_system())
	for index in range(copy.size() - 1, 0, -1):
		var other := random.randi_range(0, index)
		var held: Variant = copy[index]
		copy[index] = copy[other]
		copy[other] = held
	return copy
