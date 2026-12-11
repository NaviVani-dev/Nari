class_name DiscoverSection extends VBoxContainer

signal item_focused(item: Dictionary)
signal first_built
signal reached

const KINDS := ["quick_picks", "tracks", "track_list", "albums", "artists", "playlists", "mixes", "about"]
const BUILD_BUDGET_USEC := 6000
const AHEAD := 0.25
const REACH := 0.5
const MIX_CARD := preload("res://ui/shared/MixCard.tscn")

static var _budget_frame := -1
static var _budget_start := 0

@export var card_size := Vector2(340, 500)
@export var shelf_gap := 20.0
@export var row_width := 760.0
@export var row_peek := 0.85
@export var pick_rows := 4
@export var list_limit := 5
@export var skeleton_cards := 6
@export var appear_scale := 0.9
@export var appear_time := 0.35

@onready var title: NariLabel = %Title
@onready var more: NariButton = %More
@onready var about: NariButton = %About
@onready var shelf_area: Control = %ShelfArea
@onready var shelf: ShelfScroll = %Shelf
@onready var left: NariButton = %Left
@onready var right: NariButton = %Right
@onready var row: HBoxContainer = %Row
@onready var rows: VBoxContainer = %Rows
@onready var grid_shelf: ScrollContainer = %GridShelf
@onready var grid: GridContainer = %Grid

var spec: Dictionary = {}
var items: Array = []
var skeleton := false
var settled := false
var _appeared := false
var _generation := 0
var _held := 0
var _last_scroll := 0.0
var _fill_queued := false

func _ready() -> void:
	add_to_group("discover_sections")
	InputGlyphs.mode_changed.connect(refresh_dim.unbind(1))
	left.pressed.connect(func(): _pager().scroll_page_left())
	right.pressed.connect(func(): _pager().scroll_page_right())
	more.pressed.connect(func(): (spec.get("more") as Callable).call())
	about.pressed.connect(func(): (spec.get("open", func(): pass) as Callable).call())
	resized.connect(_fit_grid)
	row.item_rect_changed.connect(_queue_fill)
	grid.item_rect_changed.connect(_queue_fill)
	_fit_grid()

func _fit_grid() -> void:
	var width := _pick_width()
	for child: Control in grid.get_children():
		child.custom_minimum_size.x = width

func _pick_width() -> float:
	if Main.desktop:
		return floorf((size.x - grid.get_theme_constant("h_separation")) * 0.5)
	return minf(row_width, size.x * row_peek)

func _pager() -> ShelfScroll:
	return grid_shelf if grid_shelf.visible else shelf

func _is_near() -> bool:
	var screen := get_viewport_rect()
	return get_global_rect().intersects(screen.grow_side(SIDE_BOTTOM, screen.size.y * AHEAD))

func _process(_delta: float) -> void:
	if not _is_near():
		return
	reached.emit()
	if _held > 0:
		_fill_held()
	if not _appeared and (skeleton or settled) and get_global_rect().intersects(get_viewport_rect()):
		_appear()
	var pager := _pager()
	var touch := pager.is_visible_in_tree() and not InputGlyphs.navigating()
	left.visible = touch and (pager.can_scroll_left() or pager.can_scroll_right())
	right.visible = left.visible
	left.disabled = not pager.can_scroll_left()
	right.disabled = not pager.can_scroll_right()

func _appear() -> void:
	_appeared = true
	pivot_offset = Vector2(0.0, size.y * 0.5)
	scale = Vector2.ONE * appear_scale
	modulate.a = 0.0
	var tween := create_tween().set_parallel(true).set_trans(Tween.TRANS_CUBIC).set_ease(Tween.EASE_OUT)
	tween.tween_property(self, "scale", Vector2.ONE, appear_time)
	tween.tween_property(self, "modulate:a", 1.0, appear_time)

static func _over_budget() -> bool:
	var frame := Engine.get_process_frames()
	if frame != _budget_frame:
		_budget_frame = frame
		_budget_start = Time.get_ticks_usec()
		return false
	return Time.get_ticks_usec() - _budget_start > BUILD_BUDGET_USEC

func show_skeleton() -> void:
	if settled:
		return
	skeleton = true
	title.text = ""
	title.skeleton = true
	shelf_area.visible = true
	rows.visible = false
	grid_shelf.visible = false
	for index in skeleton_cards:
		var card := _card(Items.card("", "", "loading", "", func(): pass))
		card.focus_mode = Control.FOCUS_NONE
		card.mouse_filter = Control.MOUSE_FILTER_IGNORE
		row.add_child(card)

func show_section(section: Dictionary, found: Array) -> void:
	settled = true
	skeleton = false
	_generation += 1
	var generation := _generation
	spec = section
	items = found
	title.skeleton = false
	title.text = str(section.get("title", ""))
	var kind := str(section.get("kind", "tracks"))
	shelf_area.visible = kind in ["tracks", "albums", "artists", "playlists", "mixes"]
	rows.visible = kind == "track_list"
	grid_shelf.visible = kind == "quick_picks"
	more.visible = section.get("more") is Callable
	about.visible = kind == "about"
	about.text = str(section.get("text", ""))
	if about.visible:
		first_built.emit()
	var shown := items.slice(0, list_limit) if kind == "track_list" else items
	grid.columns = maxi(1, ceili(shown.size() / float(pick_rows)))
	var target: Container = row if shelf_area.visible else rows if rows.visible else grid
	for box: Container in [row, rows, grid]:
		if box != target:
			_clear(box)
	var existing := target.get_children()
	var lazy: bool = Main.desktop and target != rows
	var used := 0
	_held = 0
	for item: Dictionary in shown:
		var far := used > 0 and shelf_area.visible and not _is_near()
		if far or _over_budget():
			await (reached if far else get_tree().process_frame)
			if generation != _generation or not is_inside_tree():
				return
		var slot: Control = existing[used] if used < existing.size() else null
		var piece: Control
		if lazy and used > 0 and not str(item.get("id", "")).is_empty() and not _in_reach(target, used):
			piece = slot if slot and not slot is NariButton else Control.new()
			piece.custom_minimum_size = target.get_child(0).get_combined_minimum_size()
			piece.size_flags_horizontal = Control.SIZE_SHRINK_BEGIN
			piece.mouse_filter = Control.MOUSE_FILTER_IGNORE
			piece.set_meta("discover_item", item)
			_held += 1
		else:
			piece = _build(kind, item, slot as NariButton)
			if piece == null:
				continue
		used += 1
		if piece != slot:
			if slot:
				target.remove_child(slot)
				slot.queue_free()
			target.add_child(piece)
			target.move_child(piece, used - 1)
		if piece is NariButton:
			_wire(piece, kind, item)
		if used == 1:
			first_built.emit()
	for leftover: Node in existing.slice(used):
		target.remove_child(leftover)
		leftover.queue_free()

func _wire(button: NariButton, kind: String, item: Dictionary) -> void:
	if button is SongItemV:
		button.on_play = _play_of(kind, item, tracks_of_items())
		button.artist_id = str(item.get("artist_id", ""))
	button.focus_mode = Control.FOCUS_ALL
	button.mouse_filter = Control.MOUSE_FILTER_PASS
	if not button.has_meta("discover_wired"):
		button.set_meta("discover_wired", true)
		button.add_to_group("discover_items")
		button.focus_entered.connect(_dim_all)
		button.focus_exited.connect(_dim_all)
		button.focus_entered.connect(_fill_near.bind(button))
	var focused: Callable = button.get_meta("discover_focus", Callable())
	if focused.is_valid() and button.focus_entered.is_connected(focused):
		button.focus_entered.disconnect(focused)
	focused = item_focused.emit.bind(_describe(kind, item))
	button.set_meta("discover_focus", focused)
	button.focus_entered.connect(focused)
	_dim(button)

func _in_reach(box: Container, index: int) -> bool:
	var pager := _pager()
	var width := pager.size.x if pager.size.x > 0.0 else get_viewport_rect().size.x
	var first: Control = box.get_child(0)
	var gap := float(box.get_theme_constant("h_separation" if box is GridContainer else "separation"))
	var column := index % maxi(grid.columns, 1) if box is GridContainer else index
	var x := column * (first.get_combined_minimum_size().x + gap)
	var scrolled := -pager.pos.x
	return x < scrolled + width * (1.0 + REACH) and x > scrolled - width * REACH - first.get_combined_minimum_size().x

func _queue_fill() -> void:
	if _held > 0 and not _fill_queued:
		_fill_queued = true
		_fill_held.call_deferred()

func _fill_near(button: Control) -> void:
	if _held > 0:
		var width := _pager().size.x
		_fill_held(button.get_global_rect().grow_individual(width, 0.0, width, 0.0))

func _fill_held(around := Rect2()) -> void:
	_fill_queued = false
	if _held <= 0 or not is_inside_tree():
		return
	var kind := str(spec.get("kind", "tracks"))
	var box: Container = grid if grid_shelf.visible else row
	var pager := _pager()
	var step := pager.pos.x - _last_scroll
	_last_scroll = pager.pos.x
	var shown := pager.get_global_rect()
	shown = shown.grow_side(SIDE_LEFT if step > 0.0 else SIDE_RIGHT, absf(step) * 2.0)
	if around.has_area():
		shown = shown.merge(around)
	for index in box.get_child_count():
		var held: Control = box.get_child(index)
		if held is NariButton or not held.has_meta("discover_item"):
			continue
		var urgent := held.get_global_rect().intersects(shown)
		if not urgent and (not _in_reach(box, index) or _over_budget()):
			continue
		var item: Dictionary = held.get_meta("discover_item")
		var button := _build(kind, item)
		_held -= 1
		held.remove_meta("discover_item")
		if button == null:
			continue
		var spot := Rect2(held.position, held.size)
		box.remove_child(held)
		held.queue_free()
		box.add_child(button)
		box.move_child(button, index)
		button.position = spot.position
		_wire(button, kind, item)

func _clear(box: Container) -> void:
	for child in box.get_children():
		box.remove_child(child)
		child.queue_free()

func refresh_dim() -> void:
	for box: Container in [row, rows, grid]:
		for button: Control in box.get_children():
			_dim(button)

func _dim_all() -> void:
	get_tree().call_group("discover_sections", "refresh_dim")

func _dim(button: Control) -> void:
	var focus := get_viewport().gui_get_focus_owner()
	var active := InputGlyphs.navigating() and focus != null and focus.is_in_group("discover_items")
	button.modulate.a = FocusScroll.UNFOCUSED_OPACITY if active and button != focus else 1.0

func first_item() -> Control:
	if skeleton:
		return null
	if about.visible:
		return about
	for box: Container in [row, rows, grid]:
		if box.is_visible_in_tree() and box.get_child_count() > 0:
			return box.get_child(0)
	return null

func _build(kind: String, item: Dictionary, reuse: NariButton = null) -> NariButton:
	var id := str(item.get("id", ""))
	if id.is_empty():
		return null
	var tracks := items.filter(func(entry: Dictionary) -> bool: return not str(entry.get("id", "")).is_empty())
	match kind:
		"quick_picks", "track_list":
			var song := Items.song(item, MediaPlayer.play_tracks.bind(tracks, id), func(): ItemMenu.track(item), reuse as SongItem)
			if kind == "quick_picks":
				song.custom_minimum_size.x = _pick_width() if size.x > 0.0 else row_width
			return song
		"tracks":
			var cover := MediaPlayer.cover_of(item)
			return _card(Items.card(str(item.get("title", "")), str(item.get("artist", "")), cover[0], cover[1], MediaPlayer.play_tracks.bind(tracks, id), func(): ItemMenu.track(item), reuse as SongItemV, ["track", id], bool(item.get("live", false))))
		"albums":
			return _card(Items.card(str(item.get("title", "")), str(item.get("artist", "")), MediaPlayer.COVER_ALBUM, id, Main.change_page.bind(Main.Pages.Album, {"album_id": id}), func(): ItemMenu.album(item), reuse as SongItemV, ["album", id]))
		"artists":
			return _card(Items.card(str(item.get("name", "")), "", MediaPlayer.COVER_ARTIST, id, Main.change_page.bind(Main.Pages.Artist, {"artist_id": id}), func(): ItemMenu.artist(item), reuse as SongItemV, ["artist", id]))
		"playlists":
			return _card(Items.card(str(item.get("name", "")), _playlist_subtitle(item), MediaPlayer.COVER_PLAYLIST, MediaPlayer.playlist_cover_id(item), Main.change_page.bind(Main.Pages.Playlist, {"playlist_id": id}), func(): ItemMenu.playlist(item), reuse as SongItemV))
		"mixes":
			var mix: MixCard = reuse if reuse is MixCard else MIX_CARD.instantiate()
			mix.show_mix(item)
			Items.handlers(mix, Main.change_page.bind(Main.Pages.Playlist, {"playlist_id": id}), func(): ItemMenu.playlist(item))
			return _card(mix)
	return null

func tracks_of_items() -> Array:
	return items.filter(func(entry: Dictionary) -> bool: return not str(entry.get("id", "")).is_empty())

func _play_of(kind: String, item: Dictionary, tracks: Array) -> Callable:
	var id := str(item.get("id", ""))
	match kind:
		"tracks":
			return MediaPlayer.play_tracks.bind(tracks, id)
		"albums":
			return Items.play_of("album", id)
		"artists":
			return Items.play_of("artist", id)
		"playlists", "mixes":
			return Items.play_of("playlist", id)
	return Callable()

func _card(card: NariButton) -> NariButton:
	if not Main.desktop:
		card.custom_minimum_size = card_size
	shelf_area.custom_minimum_size.y = maxf(shelf_area.custom_minimum_size.y, card.custom_minimum_size.y + shelf_gap)
	card.size_flags_horizontal = Control.SIZE_SHRINK_BEGIN
	return card

static func _describe(kind: String, item: Dictionary) -> Dictionary:
	var id := str(item.get("id", ""))
	match kind:
		"albums":
			return {"title": item.get("title", ""), "subtitle": item.get("artist", ""), "cover_kind": MediaPlayer.COVER_ALBUM, "cover_id": id, "like": ["album", id], "item": item}
		"artists":
			return {"title": item.get("name", ""), "subtitle": "", "cover_kind": MediaPlayer.COVER_ARTIST, "cover_id": id, "like": ["artist", id], "item": item}
		"playlists", "mixes":
			return {"title": item.get("name", ""), "subtitle": _playlist_subtitle(item), "cover_kind": MediaPlayer.COVER_PLAYLIST, "cover_id": MediaPlayer.playlist_cover_id(item), "item": item}
	var cover := MediaPlayer.cover_of(item)
	return {"title": item.get("title", ""), "subtitle": item.get("artist", ""), "cover_kind": cover[0], "cover_id": cover[1], "like": ["track", id], "item": item}

static func _song_count(item: Dictionary) -> String:
	return MediaPlayer.format_song_count(int(item["song_count"])) if item.has("song_count") else ""

static func _playlist_subtitle(item: Dictionary) -> String:
	return str(item["description"]) if item.has("description") else _song_count(item)
