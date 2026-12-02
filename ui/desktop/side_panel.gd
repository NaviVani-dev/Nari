class_name SidePanel extends VBoxContainer

const EMPTY_MESSAGE := preload("res://ui/shared/EmptyMessage.tscn")
const QUEUE_ICON := preload("res://assets/icons/queue_music.svg")
const TITLES := {"queue": "Queue", "lyrics": "Lyrics"}

@onready var title: NariLabel = %Title
@onready var action: NariButton = %Action
@onready var screens: Control = %Screens
@onready var queue_list: ScrollList = %Queue
@onready var lyrics: LyricsVisualizer = %Lyrics
@onready var tab_shelf: ShelfScroll = %TabShelf
@onready var tab_left: NariButton = %TabLeft
@onready var tab_right: NariButton = %TabRight
@onready var queue_empty: EmptyMessage = _build_queue_notice()
@onready var _areas := {"queue": %QueueArea, "lyrics": lyrics}
@onready var _buttons := {"queue": %QueueTab, "lyrics": %LyricsTab}

var tab := "queue"
var _titles := TITLES.duplicate()
var _lyrics_song_id := ""
var _feed: QueueFeed

func _ready() -> void:
	Themes.add_part("side_panel", self)
	_mount_plugin_tabs()
	for key: String in _buttons:
		_buttons[key].pressed.connect(show_tab.bind(key))
	action.pressed.connect(_press_action)
	lyrics.line_selected.connect(func(position_ms: int): MediaPlayer.seek(position_ms))
	MediaPlayer.playback_changed.connect(_update)
	MediaPlayer.lyrics.lyrics_ready.connect(func(song_id: String, found: Dictionary):
		if song_id == _lyrics_song_id:
			lyrics.finish_loading(found))
	tab_left.pressed.connect(tab_shelf.scroll_page_left)
	tab_right.pressed.connect(tab_shelf.scroll_page_right)
	tab_shelf.scroll_ended.connect(_refresh_pager)
	tab_shelf.resized.connect(_refresh_pager.call_deferred)
	%Tabs.resized.connect(_refresh_pager.call_deferred)
	visibility_changed.connect(_refresh_process)
	_feed = QueueFeed.new(queue_list, queue_empty)
	show_tab(tab)

func _mount_plugin_tabs() -> void:
	for spec: Dictionary in Plugins.now_playing_tabs:
		var key := str(spec["id"])
		var button: NariButton = %LyricsTab.duplicate()
		button.icon = spec["icon"]
		button.tooltip_text = str(spec.get("title", key))
		%Tabs.add_child(button)
		var area := MarginContainer.new()
		area.hide()
		screens.add_child(area)
		UI.fill(area)
		(spec["build"] as Callable).call(area)
		_areas[key] = area
		_buttons[key] = button
		_titles[key] = str(spec.get("title", key))

func tabs() -> Array:
	return _buttons.keys().map(func(key: String) -> Dictionary: return {"key": key, "icon": _buttons[key].icon, "title": _titles[key]})

func _build_queue_notice() -> EmptyMessage:
	var notice: EmptyMessage = EMPTY_MESSAGE.instantiate()
	notice.show_message([QUEUE_ICON, "Queue empty!", "Songs you add to the queue show up here"])
	notice.hide()
	notice.size_flags_vertical = Control.SIZE_EXPAND_FILL
	%QueueArea.add_child(notice)
	return notice

func show_tab(key: String) -> void:
	var leaving: Control = _areas.get(tab)
	tab = key
	for name: String in _buttons:
		_buttons[name].indicator = name == key
	if is_visible_in_tree() and leaving != _areas[key]:
		UI.swap(leaving, _areas[key])
	else:
		for name: String in _areas:
			_areas[name].visible = name == key
	title.text = _titles.get(key, "")
	action.visible = key == "queue"
	_update(MediaPlayer.get_playback_state())

func _refresh_pager() -> void:
	tab_left.visible = tab_shelf.can_scroll_left()
	tab_right.visible = tab_shelf.can_scroll_right()

func _press_action() -> void:
	Dialog.confirm("Clear the upcoming songs?", "Clear", MediaPlayer.clear_upcoming, true)

func _process(_delta: float) -> void:
	lyrics.set_playback_position(MediaPlayer.get_position())

func _refresh_process() -> void:
	set_process(is_visible_in_tree() and tab == "lyrics" and MediaPlayer.is_playing())

func _update(_state: Dictionary) -> void:
	_refresh_process()
	if tab == "queue":
		_feed.update()
	elif tab == "lyrics":
		_load_lyrics(str(MediaPlayer.get_current_song().get("id", "")))

func _load_lyrics(song_id: String) -> void:
	if song_id == _lyrics_song_id:
		return
	_lyrics_song_id = song_id
	var found: Dictionary = {}
	if not song_id.is_empty():
		found = await MediaPlayer.lyrics.get_lyrics(song_id)
	if song_id != _lyrics_song_id:
		return
	lyrics.set_lyrics(found)
	lyrics.loading = not song_id.is_empty() and MediaPlayer.lyrics.searches_online()
	if not song_id.is_empty():
		MediaPlayer.lyrics.request(song_id)
	lyrics.set_playback_position(MediaPlayer.get_position())
