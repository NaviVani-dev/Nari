class_name SidePanel extends VBoxContainer

const SOUNDBOARD_GRID := preload("res://ui/shared/SoundboardGrid.tscn")
const EMPTY_MESSAGE := preload("res://ui/shared/EmptyMessage.tscn")
const QUEUE_ICON := preload("res://assets/icons/queue_music.svg")
const TITLES := {"queue": "Queue", "lyrics": "Lyrics", "effects": "Effects", "soundboard": "Soundboard"}

@onready var title: NariLabel = %Title
@onready var action: NariButton = %Action
@onready var screens: Control = %Screens
@onready var current: Control = %Current
@onready var up_next: Control = %UpNext
@onready var queue_list: ScrollList = %Queue
@onready var lyrics: LyricsVisualizer = %Lyrics
@onready var effects: Control = %Effects
@onready var effects_locked: Control = %EffectsLocked
@onready var queue_empty: EmptyMessage = _build_queue_notice()
@onready var _areas := {"queue": %QueueArea, "lyrics": lyrics, "effects": effects, "soundboard": _build_soundboard()}
@onready var _buttons := {"queue": %QueueTab, "lyrics": %LyricsTab, "effects": %EffectsTab, "soundboard": %SoundboardTab}

var tab := "queue"
var _titles := TITLES.duplicate()
var _current_row: SongItem
var _lyrics_song_id := ""
var _queue_signature := ""

func _ready() -> void:
	Themes.add_part("side_panel", self)
	_mount_plugin_tabs()
	for key: String in _buttons:
		_buttons[key].pressed.connect(show_tab.bind(key))
	%Close.pressed.connect(hide)
	%Full.pressed.connect(_open_full)
	action.pressed.connect(_press_action)
	lyrics.line_selected.connect(func(position_ms: int): MediaPlayer.seek(position_ms))
	MediaPlayer.playback_changed.connect(_update)
	MediaPlayer.lyrics.lyrics_ready.connect(func(song_id: String, found: Dictionary):
		if song_id == _lyrics_song_id:
			lyrics.finish_loading(found))
	Plugins.output_changed.connect(_swap_effects)
	if Plugins.effects.is_empty():
		effects.get_node("%PluginEffects").free()
	UI.pager_arrows(effects.get_node("%Pages"), effects.get_node("%LeftButton"), effects.get_node("%RightButton"))
	visibility_changed.connect(_refresh_process)
	show_tab(tab)

func _mount_plugin_tabs() -> void:
	for spec: Dictionary in Plugins.now_playing_tabs:
		var key := str(spec["id"])
		var button: NariButton = %SoundboardTab.duplicate()
		button.icon = spec["icon"]
		button.tooltip_text = str(spec.get("title", key))
		%SoundboardTab.add_sibling(button)
		var area := MarginContainer.new()
		area.hide()
		screens.add_child(area)
		UI.fill(area)
		(spec["build"] as Callable).call(area)
		_areas[key] = area
		_buttons[key] = button
		_titles[key] = str(spec.get("title", key))

func _build_soundboard() -> SoundboardGrid:
	var grid: SoundboardGrid = SOUNDBOARD_GRID.instantiate()
	grid.interactive = false
	grid.hide()
	screens.add_child(grid)
	UI.fill(grid)
	return grid

func _build_queue_notice() -> EmptyMessage:
	var notice: EmptyMessage = EMPTY_MESSAGE.instantiate()
	notice.show_message([QUEUE_ICON, "Queue empty!", "Songs you add to the queue show up here"])
	notice.hide()
	notice.size_flags_vertical = Control.SIZE_EXPAND_FILL
	%QueueArea.add_child(notice)
	return notice

func show_tab(key: String) -> void:
	tab = key
	for name: String in _buttons:
		_buttons[name].indicator = name == key
	for name: String in _areas:
		_areas[name].visible = name == key
	title.text = _titles.get(key, "")
	action.visible = key == "queue"
	action.text = "Clear"
	_swap_effects()
	_queue_signature = ""
	_update(MediaPlayer.get_playback_state())

func _swap_effects() -> void:
	var locked := Plugins.is_output_connected()
	effects.visible = tab == "effects" and not locked
	effects_locked.visible = tab == "effects" and locked
	if tab == "effects":
		action.visible = not locked
		action.text = "Reset"

func _press_action() -> void:
	if tab == "queue":
		Dialog.confirm("Clear the upcoming songs?", "Clear", MediaPlayer.clear_upcoming, true)
	elif tab == "effects":
		MediaPlayer.reset_music_distortion()

func _process(_delta: float) -> void:
	lyrics.set_playback_position(MediaPlayer.get_position())

func _refresh_process() -> void:
	set_process(is_visible_in_tree() and tab == "lyrics" and MediaPlayer.is_playing())

func _open_full() -> void:
	hide()
	Main.change_page(Main.Pages.NowPlaying)

func _update(state: Dictionary) -> void:
	_refresh_process()
	if tab == "queue":
		_load_queue(state)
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

func _load_queue(state: Dictionary) -> void:
	var index := int(state.get("index", -1))
	var signature := "%d:%d" % [int(state.get("queue_version", 0)), index]
	if signature == _queue_signature:
		return
	_queue_signature = signature
	_show_current()
	var queue: Array = await MediaPlayer.get_queue()
	var start := clampi(index + 1, 0, queue.size())
	var empty := start >= queue.size()
	queue_empty.visible = empty
	queue_list.visible = not empty
	up_next.visible = not empty
	queue_list.set_items(range(start, queue.size()), func(position: int):
		var row := Items.song(queue[position], func(): MediaPlayer.skip_to_queue_index(position))
		row.removable = true
		row.remove_requested.connect(MediaPlayer.remove_from_queue.bind(position))
		return row)

func _show_current() -> void:
	var song := MediaPlayer.get_current_song()
	current.visible = not song.is_empty()
	if song.is_empty():
		return
	_current_row = Items.song(song, MediaPlayer.toggle, ItemMenu.now_playing.bind(song), _current_row)
	if not _current_row.is_inside_tree():
		current.add_child(_current_row)
