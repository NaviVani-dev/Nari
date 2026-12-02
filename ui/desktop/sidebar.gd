extends NariPanelContainer

const ITEM := preload("res://ui/desktop/SidebarItem.tscn")
const HOME_ICON := preload("res://assets/icons/home.svg")
const COMPACT_WIDTH := 132.0
const SEARCH_DELAY := 0.25
const SEARCH_GAP := 12.0
const RESIZE_TIME := 0.3

@onready var nav: VBoxContainer = %Nav
@onready var search: NariLineEdit = %Search
@onready var search_gap: Control = %SearchGap
@onready var search_popup: Control = %SearchPopup
@onready var search_hits: VBoxContainer = %SearchHits

var _search_id := 0
@onready var header: Control = %PlaylistsHeader
@onready var playlists: ScrollList = %Playlists
@onready var wide_width := custom_minimum_size.x:
	set(value):
		wide_width = value
		if not compact and not (_resize and _resize.is_running()):
			custom_minimum_size.x = value

var compact := false:
	set(value):
		if compact == value:
			return
		compact = value
		if _resize:
			_resize.kill()
		if compact:
			_load()
		clip_contents = true
		_resize = create_tween().set_trans(Tween.TRANS_CUBIC).set_ease(Tween.EASE_OUT)
		_resize.tween_property(self, "custom_minimum_size:x", COMPACT_WIDTH if compact else wide_width, 0.0 if Main.reduce_motion else RESIZE_TIME)
		_resize.tween_callback(_settle)

var _resize: Tween

func _settle() -> void:
	clip_contents = false
	if not compact:
		_load()

func _ready() -> void:
	super()
	Main.page_changed.connect(_mark.unbind(2))
	Plugins.plugins_changed.connect(_load)
	MediaPlayer.playlists_changed.connect(_load)
	MediaPlayer.library_changed.connect(_load)
	search.text_submitted.connect(_search)
	search.text_changed.connect(_suggest)
	search.focus_exited.connect(func(): get_tree().create_timer(SEARCH_DELAY).timeout.connect(search_popup.hide))
	Main.page_changed.connect(search_popup.hide.unbind(2))
	_load()

func _entries() -> Array:
	var entries: Array = [{"title": "Home", "icon": HOME_ICON, "page": Main.Pages.Home}]
	var hidden: Array = [Main.Pages.Discover, Main.Pages.Settings] if compact else [Main.Pages.Discover, Main.Pages.Settings, Main.Pages.Search]
	entries.append_array(HomeView.entries(true).filter(func(entry: Dictionary): return not entry.get("page") in hidden))
	return entries

func _load() -> void:
	search.visible = not compact
	search_gap.visible = not compact
	for child in nav.get_children():
		nav.remove_child(child)
		child.queue_free()
	for entry: Dictionary in _entries():
		nav.add_child(_build(entry))
	_mark()
	var found: Array = [] if compact else await MediaPlayer.get_playlists()
	header.visible = not found.is_empty()
	playlists.visible = header.visible
	playlists.set_items(found, _build_playlist)

func _build(entry: Dictionary) -> NariButton:
	var item: NariButton = ITEM.instantiate()
	item.set_meta(&"entry", entry)
	item.set_meta(&"rest", {"flat": item.flat, "bg": item.bg_color, "gradient": item.gradient_color, "fg": item.fg_color})
	item.text = "" if compact else str(entry["title"])
	item.tooltip_text = str(entry["title"])
	item.icon = entry.get("icon")
	item.pressed.connect(_open.bind(entry))
	return item

func _build_playlist(playlist: Dictionary) -> Control:
	var playlist_id := str(playlist.get("id", ""))
	var subtitle := MediaPlayer.format_song_count(int(playlist.get("song_count", 0)))
	var open := Main.change_page.bind(Main.Pages.Playlist, {"playlist_id": playlist_id})
	return Items.row(str(playlist.get("name", "")), subtitle, MediaPlayer.COVER_PLAYLIST, MediaPlayer.playlist_cover_id(playlist), open, ItemMenu.playlist.bind(playlist))

func _mark() -> void:
	for item: NariButton in nav.get_children():
		var entry: Dictionary = item.get_meta(&"entry")
		_paint(item, entry.get("page") == Main.current_page and entry.get("data", {}) == Main.current_data)

func _paint(item: NariButton, active: bool) -> void:
	var rest: Dictionary = item.get_meta(&"rest")
	item.flat = rest["flat"] and not active
	item.bg_color = item.focus_bg_color if active else rest["bg"]
	item.gradient_color = item.focus_gradient_color if active else rest["gradient"]
	item.fg_color = item.focus_fg_color if active else rest["fg"]

func _open(entry: Dictionary) -> void:
	if entry.has("action"):
		(entry["action"] as Callable).call()
	elif entry.has("page"):
		Main.change_page(entry["page"], entry.get("data", {}))

func _search(text: String) -> void:
	_search_id += 1
	Main.change_page(Main.Pages.Search, {"query": text.strip_edges()})

func _suggest(text: String) -> void:
	_search_id += 1
	var id := _search_id
	await get_tree().create_timer(SEARCH_DELAY).timeout
	var query := text.strip_edges()
	if id != _search_id:
		return
	if query.is_empty():
		search_popup.hide()
		return
	var found: Dictionary = await MediaPlayer.search(query)
	if id != _search_id or not search.has_focus():
		return
	for child in search_hits.get_children():
		child.queue_free()
	var hits: Array = found.get("artists", []).slice(0, 2).map(_artist_hit) + found.get("albums", []).slice(0, 2).map(_album_hit) + found.get("tracks", []).slice(0, 4).map(_track_hit)
	for hit: Control in hits:
		search_hits.add_child(hit)
	search_popup.visible = not hits.is_empty()
	search_popup.reset_size()
	search_popup.global_position = search.global_position + Vector2(0.0, search.size.y + SEARCH_GAP)

func _track_hit(track: Dictionary) -> Control:
	return Items.song(track, MediaPlayer.play_tracks.bind([track], str(track.get("id", ""))), ItemMenu.track.bind(track))

func _album_hit(album: Dictionary) -> Control:
	var album_id := str(album.get("id", ""))
	return Items.row(str(album.get("title", "")), str(album.get("artist", "")), MediaPlayer.COVER_ALBUM, album_id, Main.change_page.bind(Main.Pages.Album, {"album_id": album_id}), ItemMenu.album.bind(album))

func _artist_hit(artist: Dictionary) -> Control:
	var artist_id := str(artist.get("id", ""))
	return Items.row(str(artist.get("name", "")), "Artist", MediaPlayer.COVER_ARTIST, artist_id, Main.change_page.bind(Main.Pages.Artist, {"artist_id": artist_id}), ItemMenu.artist.bind(artist))
