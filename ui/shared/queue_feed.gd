class_name QueueFeed extends RefCounted

const HEADER := preload("res://ui/shared/QueueHeader.tscn")
const RECENT_ICON := preload("res://assets/icons/recent.svg")
const COLLAPSE_ICON := preload("res://assets/icons/chevron_down.svg")
const ART_KINDS := {MediaPlayer.Context.ALBUM: MediaPlayer.COVER_ALBUM, MediaPlayer.Context.ARTIST: MediaPlayer.COVER_ARTIST, MediaPlayer.Context.PLAYLIST: MediaPlayer.COVER_PLAYLIST}
const RECENT_LIMIT := 20
const REVEAL_TICKS := 4
const REVEAL_RESET := 0.4

var list: FocusScroll
var empty: Control
var revealed := false
var _entries: Array = []
var _signature := ""
var _ticks := 0
var _last_tick := 0
var _from_key := ""
var _from_name := ""

func _init(scroll: FocusScroll, notice: Control) -> void:
	list = scroll
	empty = notice
	list.kind_of = func(entry: Dictionary) -> bool: return entry.has("header")
	list.item_moved.connect(_moved)
	list.gui_input.connect(_wheel)
	MediaPlayer.history_changed.connect(update.bind(true))

func update(force := false) -> void:
	var state := MediaPlayer.get_playback_state()
	var signature := "%d:%d:%s" % [int(state.get("queue_version", 0)), int(state.get("index", -1)), revealed]
	if signature == _signature and not force:
		return
	_signature = signature
	var index := int(state.get("index", -1))
	var queue: Array = await MediaPlayer.get_queue()
	var current := MediaPlayer.get_current_song()
	var from := await _from_name_of(MediaPlayer.queue_from)
	if signature != _signature:
		return
	var upcoming := queue.slice(clampi(index + 1, 0, queue.size()))
	var taken := upcoming.map(func(song: Dictionary): return str(song.get("id", "")))
	taken.append(str(current.get("id", "")))
	var recents: Array = []
	for song: Dictionary in MediaPlayer.get_history(RECENT_LIMIT):
		var id := str(song.get("id", ""))
		if not id in taken:
			taken.append(id)
			recents.push_front(song)
	var entries: Array = []
	if revealed and not recents.is_empty():
		entries.append({"header": "Recently Played", "note": "%d songs" % recents.size(), "chip_icon": COLLAPSE_ICON, "flip": true, "on_chip": reveal.bind(false)})
		entries.append_array(recents.map(func(song: Dictionary): return {"song": song, "recent": true}))
	if not current.is_empty():
		var head := {"header": "Now Playing"}
		if not revealed and not recents.is_empty():
			head.merge({"chip": str(recents.size()), "chip_icon": RECENT_ICON, "on_chip": reveal.bind(true)})
		entries.append(head)
		entries.append({"song": current, "current": true})
	if not upcoming.is_empty():
		var next_head := {"header": "Continue Playing", "note": "From " + from if not from.is_empty() else ""}
		var art: String = ART_KINDS.get(int(MediaPlayer.queue_from.get("context", -1)), "")
		if not art.is_empty():
			next_head["art"] = [art, str(MediaPlayer.queue_from.get("id", ""))]
		entries.append(next_head)
		for offset in upcoming.size():
			entries.append({"song": upcoming[offset], "queue_index": index + 1 + offset})
	empty.visible = upcoming.is_empty() and current.is_empty()
	list.visible = not empty.visible
	var headers := PackedInt32Array()
	for position in entries.size():
		if entries[position].has("header"):
			headers.append(position)
	list.container.headers = headers
	var keep := not _entries.is_empty() and list.is_visible_in_tree()
	_entries = entries
	list.set_items(entries, _build, _bind, keep)

func reveal(shown: bool) -> void:
	if shown == revealed:
		return
	revealed = shown
	await update()
	if shown:
		list.scroll_vertical = 0

func _wheel(event: InputEvent) -> void:
	var up: bool = event is InputEventMouseButton and event.pressed and event.button_index == MOUSE_BUTTON_WHEEL_UP or event is InputEventPanGesture and event.delta.y < 0.0
	if revealed or not up or list.scroll_vertical > 1:
		_ticks = 0
		return
	var now := Time.get_ticks_msec()
	_ticks = _ticks + 1 if now - _last_tick < REVEAL_RESET * 1000.0 else 1
	_last_tick = now
	if _ticks >= REVEAL_TICKS:
		_ticks = 0
		reveal(true)

func _build(entry: Dictionary) -> Control:
	if entry.has("header"):
		var header: QueueHeader = HEADER.instantiate()
		header.show_header(entry)
		return header
	var row := _song(entry)
	list.add_drag_handle(row.get_node("%Cover"), row)
	return row

func _bind(row: Control, entry: Dictionary) -> void:
	if entry.has("header"):
		row.show_header(entry)
	else:
		_song(entry, row)

func _song(entry: Dictionary, row: SongItem = null) -> SongItem:
	var song: Dictionary = entry["song"]
	var press := MediaPlayer.toggle
	var menu := ItemMenu.now_playing.bind(song)
	if entry.has("queue_index"):
		press = MediaPlayer.skip_to_queue_index.bind(entry["queue_index"])
		menu = ItemMenu.track.bind(song)
	elif entry.has("recent"):
		press = _replay.bind(str(song.get("id", "")))
		menu = ItemMenu.track.bind(song)
	row = Items.song(song, press, menu, row)
	row.removable = entry.has("queue_index")
	for connection in row.remove_requested.get_connections():
		row.remove_requested.disconnect(connection.callable)
	if row.removable:
		row.remove_requested.connect(MediaPlayer.remove_from_queue.bind(entry["queue_index"]))
	return row

func _replay(id: String) -> void:
	await MediaPlayer.play_next(id)
	MediaPlayer.next()

func _moved(from: int, to: int) -> void:
	var source: Dictionary = _entries[from]
	var target: Dictionary = _entries[to]
	if source.has("queue_index") and target.has("queue_index"):
		MediaPlayer.move_in_queue(source["queue_index"], target["queue_index"])
	else:
		update(true)

func _from_name_of(from: Dictionary) -> String:
	var key := "%s:%s" % [from.get("context", -1), from.get("id", "")]
	if key == _from_key:
		return _from_name
	var id := str(from.get("id", ""))
	var found := {}
	match int(from.get("context", -1)):
		MediaPlayer.Context.ALL:
			found = {"title": "Library"}
		MediaPlayer.Context.ALBUM:
			found = await MediaPlayer.get_album(id)
		MediaPlayer.Context.ARTIST:
			found = await MediaPlayer.get_artist(id)
		MediaPlayer.Context.PLAYLIST:
			found = await MediaPlayer.get_playlist(id)
	_from_key = key
	_from_name = str(found.get("title", found.get("name", "")))
	return _from_name

func focus() -> void:
	list.focus_item(maxi(_entries.find_custom(func(entry: Dictionary) -> bool: return not entry.has("header")), 0))
