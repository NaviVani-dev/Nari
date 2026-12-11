extends Node

signal page_changed(page: Pages, data: Dictionary)
signal insets_changed(insets: Vector4)
signal dual_changed(enabled: bool)
signal desktop_changed(enabled: bool)
signal margins_changed
signal side_panel_requested(tab: String)
signal header_changed
signal mini_changed(enabled: bool)
signal mini_resized(pixels: Vector2i)
signal tray_requested
signal tray_changed(hidden: bool)
signal window_refresh_requested
signal window_resized
signal scale_changed

enum Pages { Home, Tracks, Albums, Artists, Playlists, Album, Artist, Playlist, NowPlaying, Settings, Soundboard, Welcome, Search, About, Discover, Web, Marketplace, Folders, MiniPlayer }

const PAGE_SCENES := {
	Pages.Home: "Home",
	Pages.Tracks: "Tracks",
	Pages.Albums: "Albums",
	Pages.Artists: "Artists",
	Pages.Playlists: "Playlists",
	Pages.Album: "Album",
	Pages.Artist: "Artist",
	Pages.Playlist: "Playlist",
	Pages.NowPlaying: "NowPlaying",
	Pages.Settings: "Settings",
	Pages.Soundboard: "Soundboard",
	Pages.Welcome: "Welcome",
	Pages.Search: "Search",
	Pages.About: "About",
	Pages.Discover: "Discover",
	Pages.Web: "Web",
	Pages.Marketplace: "Marketplace",
	Pages.Folders: "Folders",
	Pages.MiniPlayer: "MiniPlayer",
}
const SCREENS_PATH := "res://ui/screens/%s/%s.tscn"
const FADE_TIME := 0.15
const TRANSITION_TIME := 0.22
const TRANSITION_SHIFT := 0.3
const PAGE_TRANSITIONS := ["slide", "fade", "none"]
const CONTENT_FADE := 0.3
const HINTS_NAME := "AppHints"
const SETUP_FILE := "user://OOBE.txt"
const MARGINS := ["margin_left", "margin_top", "margin_right", "margin_bottom"]
const BLEED_GROUP := "full_bleed"
const PRELOAD_IDLE_MS := 600
const MODAL_PAGES := [Pages.Settings]

var setup_done := FileAccess.file_exists(SETUP_FILE)
var loading_held := true
var dual := true
var desktop := false
var modal_swap := false
var desktop_reserve := Vector4.ZERO
var insets := Vector4.ZERO
var notch := 0.0
var shortcuts: Array = []
var header_shown := false
var header_subtitle := ""
var header_actions: Array = []
var reduce_motion := false
var mini := false
var mini_minimum := Vector2i.ZERO
var current_page: Pages = Pages.Home
var current_data: Dictionary = {}
var hints_reserve: Array[float] = [0.0, 0.0]
var bar_reserve: Array[float] = [0.0, 0.0]

var _scenes: Dictionary = {}
var _requested: Dictionary = {}
var _top_view: Node
var _bottom_view: Node
var _page: Page
var _under: Page
var _under_state: Dictionary = {}
var _containers: Dictionary = {}
var _margins: Dictionary = {}
var _history: Array[Dictionary] = []
var _forward: Array[Dictionary] = []
var _going_forward := false
var _opened_now_playing := false
var _had_song := false
var _dialogs: Array[Dialog] = []
var _content_hidden := false
var _content_fade: Tween
var _last_input := 0
var _preloading := false
var _preload_again := false

func _ready() -> void:
	get_tree().node_added.connect(_on_node_added)
	get_tree().root.gui_focus_changed.connect(_on_control_hovered)
	get_tree().root.window_input.connect(func(_event: InputEvent): _last_input = Time.get_ticks_msec())
	if OS.has_feature("pc"):
		get_tree().root.files_dropped.connect(open_skins)
	loading_held = not setup_done or SettingsManager.general.boot_intro
	_had_song = not str(MediaPlayer.get_playback_state().get("current_id", "")).is_empty()
	MediaPlayer.playback_changed.connect(_on_playback_changed)
	InputGlyphs.mode_changed.connect(_on_mode_changed)
	MediaPlayer.now_playing_requested.connect(func():
		if not loading_held and _top_view and current_page != Pages.NowPlaying:
			open_now_playing())

func _exit_tree() -> void:
	Worker.finish()

func _on_mode_changed(_gamepad: bool) -> void:
	if InputGlyphs.navigating() or not _top_view:
		return
	var focused := focus_owner()
	if focused and not focused is LineEdit:
		_viewport_of(input_view()).gui_release_focus()

func register_screens(top_view: Node, bottom_view: Node, top_container: MarginContainer, bottom_container: MarginContainer) -> void:
	_top_view = top_view
	_containers = {top_view: top_container}
	Themes.add_part("top", top_container)
	Themes.add_part("top_hints", top_view.get_node(HINTS_NAME))
	_note_margins(top_container)
	if bottom_view:
		register_bottom(bottom_view, bottom_container)
	_apply_margins()
	MediaPlayer.library_loading_changed.connect(_on_library_loading_changed)
	if not loading_held and MediaPlayer.is_library_pending():
		_set_content_visible(false, true)
	dual_changed.emit(dual)

func register_bottom(bottom_view: Node, bottom_container: MarginContainer) -> void:
	_bottom_view = bottom_view
	_containers[bottom_view] = bottom_container
	Themes.add_part("bottom", bottom_container)
	Themes.add_part("bottom_hints", bottom_view.get_node(HINTS_NAME))
	_note_margins(bottom_container)
	_apply_margins()

func _note_margins(container: MarginContainer) -> void:
	var base := Vector4()
	for side in 4:
		base[side] = container.get_theme_constant(MARGINS[side])
	_margins[container] = base

func _on_library_loading_changed(loading: bool) -> void:
	if loading_held:
		return
	if loading:
		_set_content_visible(false)
		return
	if not _content_hidden:
		return
	await get_tree().create_timer(CONTENT_FADE).timeout
	if _content_hidden and not MediaPlayer.library_loading:
		_set_content_visible(true)

func is_content_hidden() -> bool:
	return _content_hidden

func _set_content_visible(shown: bool, instant: bool = false) -> void:
	_content_hidden = not shown
	if _content_fade:
		_content_fade.kill()
	var pages: Array = [_page.top, _page.bottom] if _page else []
	pages = pages.filter(func(node): return is_instance_valid(node))
	var covered := get_tree().get_nodes_in_group(&"loading_hidden")
	for node: Control in covered:
		node.mouse_behavior_recursive = Control.MOUSE_BEHAVIOR_INHERITED if shown else Control.MOUSE_BEHAVIOR_DISABLED
		node.focus_behavior_recursive = Control.FOCUS_BEHAVIOR_INHERITED if shown else Control.FOCUS_BEHAVIOR_DISABLED
	var fading: Array = pages + covered + [_top_view, _bottom_view].map(func(view): return view.get_node_or_null(HINTS_NAME) if view else null).filter(func(node): return is_instance_valid(node))
	var target := 1.0 if shown else 0.0
	if not shown:
		_viewport_of(input_view()).gui_release_focus()
	if instant:
		for node in fading:
			node.modulate.a = target
		for page in pages:
			page.visible = shown
		return
	for page in pages:
		if shown:
			page.show()
	_content_fade = create_tween().set_parallel(true)
	for node in fading:
		_content_fade.tween_property(node, "modulate:a", target, CONTENT_FADE)
	_content_fade.chain().tween_callback(func():
		for page in pages:
			if is_instance_valid(page):
				page.visible = shown
		if shown and not focus_owner():
			focus_content())

func change_page(page: Pages, data: Dictionary = {}, keep_history: bool = true, focus: int = 0) -> void:
	if not _top_view:
		return
	if _page and page == current_page and data == current_data:
		return
	var modal := desktop and page in MODAL_PAGES
	var was_modal := desktop and _page != null and current_page in MODAL_PAGES
	modal_swap = modal and was_modal
	if modal and was_modal:
		keep_history = false
	var leave_mini := mini and current_page == Pages.MiniPlayer and page != Pages.MiniPlayer
	if leave_mini:
		mini = false
	for dialog in _dialogs.duplicate():
		dialog.close()
	if was_modal and not modal and is_instance_valid(_under) and page == _under_state["page"] and data == _under_state["data"]:
		_restore_under()
		return
	var state := {"page": current_page, "data": _page_data() if _page else {}, "current": current_data, "shortcuts": shortcuts, "header": [header_shown, header_subtitle, header_actions]}
	if _page and keep_history and not _page.get("transient"):
		_history.push_back({"page": current_page, "data": _page_data(), "focus": _page_focus()})
	if keep_history and not _going_forward:
		_forward.clear()
	hide_header()
	var instance: Page = _theme_page(page, data)
	if not instance:
		instance = _scene(_layout_path(page)).instantiate()
	instance.data = data
	instance.focus_index = focus
	current_page = page
	current_data = data
	var leaving := _page
	_page = null
	if leaving and modal and not was_modal:
		_under = leaving
		_under_state = state
		_under.top.focus_behavior_recursive = Control.FOCUS_BEHAVIOR_DISABLED
	elif leaving and modal:
		leaving.top.get_parent().queue_free()
		leaving.queue_free()
	elif leaving:
		_slide_out(leaving)
	if not modal and is_instance_valid(_under):
		_slide_out(_under)
		_under = null
	shortcuts = []
	instance.remove_child(instance.top)
	_mount(instance.top, _top_view, page)
	if instance.bottom and dual:
		instance.remove_child(instance.bottom)
		_mount(instance.bottom, _bottom_view, page)
	elif instance.bottom:
		instance.bottom.free()
		instance.bottom = null
	add_child(instance)
	_page = instance
	page_changed.emit(page, data)
	if leave_mini:
		mini_changed.emit(false)

func _theme_page(page: Pages, data: Dictionary) -> Page:
	var builder := Themes.screen_builder(page)
	var built: Variant = builder.call(data) if builder.is_valid() else null
	if not built is Control:
		return null
	var instance := Page.new()
	instance.top = Control.new()
	instance.top.mouse_filter = Control.MOUSE_FILTER_IGNORE
	instance.top.add_child(built)
	built.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	instance.add_child(instance.top)
	return instance

func drop_under(page_name: String) -> void:
	if is_instance_valid(_under) and str(PAGE_SCENES[_under_state["page"]]).to_lower() == page_name:
		_slide_out(_under)
		_under = null

func _restore_under() -> void:
	var leaving := _page
	current_page = _under_state["page"]
	current_data = _under_state["current"]
	_page = _under
	_under = null
	_page.top.focus_behavior_recursive = Control.FOCUS_BEHAVIOR_INHERITED
	_slide_out(leaving)
	shortcuts = _under_state["shortcuts"]
	var header: Array = _under_state["header"]
	if header[0]:
		set_header(header[1], header[2])
	else:
		hide_header()
	page_changed.emit(current_page, current_data)

func has_second_screen() -> bool:
	return Engine.has_singleton("AynThor") and Engine.get_singleton("AynThor").has_second_screen()

func can_toggle_dual() -> bool:
	return OS.has_feature("pc") or has_second_screen()

func set_dual(enabled: bool) -> void:
	InputGlyphs.set_dual(enabled)
	if dual == enabled:
		return
	dual = enabled
	_apply_margins()
	dual_changed.emit(dual)
	if _containers.is_empty():
		return
	for dialog in _dialogs.duplicate():
		dialog.close()
	reload_page()
	preload_pages()

func set_desktop(enabled: bool) -> void:
	if desktop == enabled:
		return
	desktop = enabled
	InputGlyphs.set_gamepad(InputGlyphs.gamepad)
	InputGlyphs.set_dual(InputGlyphs.dual)
	_apply_margins()
	desktop_changed.emit(desktop)
	if _containers.is_empty():
		return
	for dialog in _dialogs.duplicate():
		dialog.close()
	reload_page()
	preload_pages()

func show_window_menu() -> void:
	var service: Object = Engine.get_singleton("MusicService") if Engine.has_singleton("MusicService") else null
	var position := DisplayServer.mouse_get_position()
	if service and service.has_method("showWindowMenu"):
		service.showWindowMenu(position.x, position.y)

func set_desktop_reserve(value: Vector4) -> void:
	if desktop_reserve == value:
		return
	desktop_reserve = value
	_apply_margins()

func _layout_path(page: Pages) -> String:
	var desktop_path := SCREENS_PATH % ["desktop", PAGE_SCENES[page]]
	if desktop and ResourceLoader.exists(desktop_path):
		return desktop_path
	return SCREENS_PATH % ["dual" if dual else "single", PAGE_SCENES[page]]

func reload_page() -> void:
	if not _page:
		return
	var focus := _page_focus()
	var state := _page_data()
	_slide_out(_page)
	_page = null
	change_page(current_page, state, false, focus)

func set_insets(value: Vector4, notch_height: float = 0.0) -> void:
	insets = value
	notch = notch_height
	_apply_margins()
	insets_changed.emit(insets)

func set_hints_reserve(screen: int, height: float) -> void:
	if is_equal_approx(height, hints_reserve[screen]):
		return
	hints_reserve[screen] = height
	_apply_margins()

func set_bar_reserve(screen: int, height: float) -> void:
	if is_equal_approx(height, bar_reserve[screen]):
		return
	bar_reserve[screen] = height
	_apply_margins()

func set_shortcuts(value: Array) -> void:
	shortcuts = value

func set_header(subtitle: String, actions: Array) -> void:
	header_shown = true
	header_subtitle = subtitle
	header_actions = actions
	header_changed.emit()

func hide_header() -> void:
	header_shown = false
	header_subtitle = ""
	header_actions = []
	header_changed.emit()

func trigger_shortcut(event: InputEvent) -> bool:
	for shortcut: Dictionary in shortcuts + header_actions:
		var action: Callable = shortcut.get("action", Callable())
		var input := InputGlyphs.action_of(shortcut.get("glyph", -1))
		if action.is_valid() and not input.is_empty() and event.is_action_pressed(input):
			action.call()
			return true
	return false

func _on_node_added(node: Node) -> void:
	if node is SmoothScrollContainer:
		node.add_child.call_deferred(EdgeScrollbar.new(node), false, Node.INTERNAL_MODE_BACK)
	if node is NariButton or node is Control and node.focus_mode != Control.FOCUS_NONE:
		var hovered: = _on_control_hovered.bind(node)
		if not node.mouse_entered.is_connected(hovered):
			node.mouse_entered.connect(hovered)
	elif node is Viewport and not node.gui_focus_changed.is_connected(_on_control_hovered):
		node.gui_focus_changed.connect(_on_control_hovered)
	if node.has_signal("selection_changed") and not node.selection_changed.is_connected(_on_selection_changed):
		node.selection_changed.connect(_on_selection_changed)
	if node is NariButton and not node.pressed.is_connected(Sfx.select):
		node.pressed.connect(Sfx.select)
	if node is Carrousel and not node.activated.is_connected(Sfx.select.unbind(1)):
		node.activated.connect(Sfx.select.unbind(1))

func _on_selection_changed(_index: int) -> void:
	haptic()

func _on_control_hovered(control: Control) -> void:
	if control.focus_mode != Control.FOCUS_NONE:
		haptic()
		Sfx.moved()

func haptic(strength: float = 1.0) -> void:
	if not SettingsManager.general.haptics:
		return
	strength = clampf(strength, 0.0, 1.0)
	for device in Input.get_connected_joypads():
		Input.start_joy_vibration(device, 0.6 * strength, 0.3 * strength, 0.1)
	Input.vibrate_handheld(15, 0.3 * strength)

func frame_edge(node: Node) -> Vector2:
	for view in _containers:
		var container: MarginContainer = _containers[view]
		if container.is_ancestor_of(node):
			var rect := container.get_global_rect()
			var right := float(container.get_theme_constant("margin_right"))
			return Vector2(rect.end.x - (right - _margins[container].z), rect.end.x - right)
	var end := (node as CanvasItem).get_viewport_rect().end.x
	return Vector2(end, end)

func _apply_margins() -> void:
	for view in _containers:
		var container: MarginContainer = _containers[view]
		var margins: Vector4 = _margins[container]
		if view == _top_view:
			margins += insets
		if view == _top_view and desktop:
			margins += desktop_reserve
		margins.y += bar_reserve[0 if view == _top_view else 1]
		if not (view == _top_view and desktop):
			margins.w += hints_reserve[0 if view == _top_view else 1]
		for side in 4:
			container.add_theme_constant_override(MARGINS[side], roundi(margins[side]))
		_bleed(view)
	margins_changed.emit()

func _bleed(view: Node, root: Node = null) -> void:
	var container: MarginContainer = _containers.get(view)
	if not container:
		return
	var scope: Node = root if root else container
	for node in get_tree().get_nodes_in_group(BLEED_GROUP):
		if node is Control and scope.is_ancestor_of(node):
			node.offset_left = -container.get_theme_constant("margin_left")
			node.offset_top = -container.get_theme_constant("margin_top")
			node.offset_right = container.get_theme_constant("margin_right")
			node.offset_bottom = container.get_theme_constant("margin_bottom")

func input_view() -> Node:
	return _bottom_view if dual and _bottom_view else _top_view

func input_root() -> Node:
	return _dialogs.back() if not _dialogs.is_empty() else input_view()

func get_page() -> Page:
	return _page

func can_go_back() -> bool:
	return not _history.is_empty()

func has_dialog() -> bool:
	return not _dialogs.is_empty()

func has_song() -> bool:
	return not str(MediaPlayer.get_playback_state().get("current_id", "")).is_empty()

func focus_owner() -> Control:
	return _viewport_of(input_view()).gui_get_focus_owner()

func preload_pages() -> void:
	if _preloading:
		_preload_again = true
		return
	_preloading = true
	await _preload_pages()
	_preloading = false
	if _preload_again:
		_preload_again = false
		preload_pages()

func _preload_pages() -> void:
	for page in PAGE_SCENES:
		var path: String = _layout_path(page)
		if _scenes.has(path) or page == Pages.MiniPlayer and not OS.has_feature("pc"):
			continue
		for script: String in _scripts_of(path, {}):
			if not ResourceLoader.has_cached(script):
				while Time.get_ticks_msec() - _last_input < PRELOAD_IDLE_MS:
					await get_tree().process_frame
				if ResourceLoader.has_cached(script):
					continue
				load(script)
				await get_tree().process_frame
		if _scenes.has(path):
			continue
		if not _requested.has(path):
			if ResourceLoader.load_threaded_request(path) != OK:
				continue
			_requested[path] = true
		while _requested.has(path) and ResourceLoader.load_threaded_get_status(path) == ResourceLoader.THREAD_LOAD_IN_PROGRESS:
			await get_tree().process_frame
		_scene(path)

func open_dialog(dialog: Dialog) -> void:
	var lock_page := func():
		if is_instance_valid(_input_page()):
			_input_page().focus_behavior_recursive = Control.FOCUS_BEHAVIOR_INHERITED if _dialogs.is_empty() else Control.FOCUS_BEHAVIOR_DISABLED
	var previous: WeakRef = weakref(focus_owner()) if _dialogs.is_empty() and focus_owner() else null
	_dialogs.append(dialog)
	input_view().add_child(dialog)
	_viewport_of(input_view()).gui_release_focus()
	lock_page.call()
	dialog.closed.connect(func():
		_dialogs.erase(dialog)
		lock_page.call()
		var target: Control = previous.get_ref() if previous else null
		if _dialogs.is_empty() and target and target.is_visible_in_tree():
			target.grab_focus())

func focus_content() -> void:
	if not _dialogs.is_empty():
		_dialogs.back().focus()
	elif desktop:
		return
	elif _page and _page.has_method("focus_content"):
		_page.focus_content()
	elif _page and _page.get("list") is FocusScroll:
		_page.list.focus_item(0)

func go_back(skip_page := false) -> bool:
	if not _dialogs.is_empty():
		if not _dialogs.back().locked:
			_dialogs.back().close()
		return true
	var focused: Node = focus_owner()
	while focused:
		if focused.has_method("go_back") and focused.go_back():
			Sfx.play("back")
			return true
		focused = focused.get_parent()
	if _page and _page.get("locked"):
		return true
	if not skip_page and _page and _page.has_method("go_back") and _page.go_back():
		Sfx.play("back")
		return true
	if _history.is_empty():
		return false
	var entry: Dictionary = _history.pop_back()
	if _page and not _page.get("transient"):
		_forward.push_back({"page": current_page, "data": _page_data(), "focus": _page_focus()})
	change_page(entry["page"], entry["data"], false, entry["focus"])
	Sfx.play("back")
	return true

func close_modal() -> void:
	for dialog in _dialogs.duplicate():
		dialog.close()
	if not desktop or not current_page in MODAL_PAGES or _history.is_empty():
		go_back(true)
		return
	var entry: Dictionary = _history.pop_back()
	change_page(entry["page"], entry["data"], false, entry["focus"])
	Sfx.play("back")

func can_go_forward() -> bool:
	return not _forward.is_empty()

func go_forward() -> bool:
	if _forward.is_empty() or not _dialogs.is_empty() or (_page and _page.get("locked")):
		return false
	var entry: Dictionary = _forward.pop_back()
	_going_forward = true
	change_page(entry["page"], entry["data"], true, entry["focus"])
	_going_forward = false
	return true

func go_home() -> void:
	_history.clear()
	_forward.clear()
	change_page(Pages.Home, {}, false)

func go_startup() -> void:
	var page: Pages = Pages.get(SettingsManager.general.startup_page, Pages.Home)
	if page == Pages.NowPlaying:
		page = Pages.Home
	_history.clear()
	_forward.clear()
	if page != Pages.Home:
		_history.push_back({"page": Pages.Home, "data": {}, "focus": 0})
	change_page(page, {}, false)

func finish_intro() -> void:
	if not setup_done:
		FileAccess.open(SETUP_FILE, FileAccess.WRITE)
		setup_done = true
	loading_held = false
	if MediaPlayer.is_library_pending():
		MediaPlayer.library_loading_changed.emit(true)
	go_startup()

func open_now_playing() -> void:
	change_page(Pages.NowPlaying)

func open_mini() -> void:
	if mini or not _top_view or not OS.has_feature("pc"):
		return
	mini = true
	mini_changed.emit(true)
	change_page(Pages.MiniPlayer)

func open_skins(paths: PackedStringArray) -> void:
	var added := ""
	for path in paths:
		if WinampSkin.skinnable(path, mini):
			added = WinampSkin.install(path)
	if added.is_empty():
		return
	WinampSkin.choose(added)
	if mini and _page and _page.has_method("wear"):
		_page.wear(added)
	else:
		open_mini()

func leave_mini() -> void:
	if SettingsManager.general.close_to_tray and not SettingsManager.general.mini_close_opens_app:
		tray_requested.emit()
	else:
		close_mini()

func resize_mini(pixels: Vector2i) -> void:
	mini_resized.emit(pixels)

func close_mini() -> void:
	if not mini:
		return
	var entry: Dictionary = _history.pop_back() if not _history.is_empty() else {"page": Pages.NowPlaying, "data": {}, "focus": 0}
	change_page(entry["page"], entry["data"], false, entry["focus"])

func _on_playback_changed(state: Dictionary) -> void:
	var loaded := not str(state.get("current_id", "")).is_empty()
	if not loading_held and loaded and not _had_song and not _opened_now_playing and not MediaPlayer.resumed and _top_view and not mini and not desktop:
		_opened_now_playing = true
		open_now_playing.call_deferred()
	_had_song = loaded

func _input_page() -> Control:
	if not _page:
		return null
	return _page.bottom if dual else _page.top

func _page_data() -> Dictionary:
	return _page.history_data() if _page.has_method("history_data") else current_data

func _page_focus() -> int:
	var list = _page.get("list")
	var selected: int = 0
	if _page.has_method("history_focus"):
		selected = _page.history_focus()
	elif list and list.has_method("get_selected"):
		selected = list.get_selected()
	return maxi(selected, 0)

func _scripts_of(path: String, seen: Dictionary) -> Array[String]:
	var scripts: Array[String] = []
	seen[path] = true
	for dependency: String in ResourceLoader.get_dependencies(path):
		var file := dependency.get_slice("::", 2) if dependency.contains("::") else dependency
		if seen.has(file):
			continue
		if file.ends_with(".gd"):
			seen[file] = true
			scripts.append(file)
		elif file.ends_with(".tscn"):
			scripts.append_array(_scripts_of(file, seen))
	return scripts

func _scene(path: String) -> PackedScene:
	if not _scenes.has(path):
		for pending: String in _requested.keys():
			var loaded := ResourceLoader.load_threaded_get(pending)
			if loaded:
				_scenes[pending] = loaded
		_requested.clear()
		if not _scenes.has(path):
			_scenes[path] = load(path)
	return _scenes[path]

func transition(key: String = "page_transition") -> Dictionary:
	var listed: Variant = Themes.active.get(key, "slide")
	var style: Dictionary = listed.duplicate() if listed is Dictionary else {"type": str(listed)}
	if not PAGE_TRANSITIONS.has(str(style.get("type", ""))):
		style["type"] = "slide"
	var material := ShaderMaterial.new()
	style["material"] = material if Themes.dress("transition", material, null) else null
	return style

func animate(tween: Tween, control: Control, style: Dictionary, entering: bool, distance: float) -> void:
	var time := float(style.get("duration" if entering else "exit", style.get("duration", TRANSITION_TIME)))
	var origin := control.position
	var shift := -distance * float(style.get("shift", TRANSITION_SHIFT))
	if style["type"] == "slide" and entering:
		control.position.y = origin.y + shift
	if style["type"] == "slide":
		tween.tween_property(control, "position:y", origin.y if entering else origin.y + shift, time) \
			.set_trans(ClassDB.class_get_integer_constant("Tween", "TRANS_" + str(style.get("trans", "cubic")).to_upper())) \
			.set_ease(ClassDB.class_get_integer_constant("Tween", "EASE_" + str(style.get("ease", "out" if entering else "in")).to_upper()))
	if style["type"] != "none" and style.get("fade", true):
		if entering:
			control.modulate.a = 0.0
		tween.tween_property(control, "modulate:a", 1.0 if entering else 0.0, time)
	var material: ShaderMaterial = style["material"]
	if material:
		var overlay := ColorRect.new()
		overlay.mouse_filter = Control.MOUSE_FILTER_IGNORE
		overlay.material = material
		material.set_shader_parameter("progress", 0.0 if entering else 1.0)
		material.set_shader_parameter("entering", entering)
		control.get_parent().add_child(overlay)
		overlay.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
		tween.tween_property(material, "shader_parameter/progress", 1.0 if entering else 0.0, time)
		tween.finished.connect(overlay.queue_free)

func _slide_out(page: Page) -> void:
	var top := page.top
	var bottom := page.bottom
	var remove := func():
		for node in [top, bottom]:
			if is_instance_valid(node):
				node.get_parent().queue_free()
		if is_instance_valid(page):
			page.queue_free()
	var panel := get_tree().get_first_node_in_group(&"modal_panel")
	if is_instance_valid(top) and panel and top.is_ancestor_of(panel):
		top.mouse_filter = Control.MOUSE_FILTER_IGNORE
		top.focus_behavior_recursive = Control.FOCUS_BEHAVIOR_DISABLED
		panel.leave(remove)
		return
	var style := transition()
	if style["type"] == "none" and not style["material"] or float(style.get("exit", 1.0)) <= 0.0:
		remove.call()
		return
	var tween := create_tween().set_parallel(true)
	if is_instance_valid(top) and _top_view:
		animate(tween, top, style, false, _view_height(_top_view))
	if is_instance_valid(bottom) and style["type"] != "none":
		tween.tween_property(bottom, "modulate:a", 0.0, float(style.get("exit", style.get("duration", TRANSITION_TIME))))
	tween.chain().tween_callback(remove)

func _viewport_of(view: Node) -> Viewport:
	return view if view is Viewport else view.get_viewport()

func _view_height(view: Node) -> float:
	return _viewport_of(view).get_visible_rect().size.y

func _mount(control: Control, view: Node, page: Pages) -> void:
	control.owner = null
	var holder := Control.new()
	holder.mouse_filter = Control.MOUSE_FILTER_IGNORE
	holder.set_meta(&"theme_page", str(PAGE_SCENES[page]).to_lower())
	if desktop and page in MODAL_PAGES:
		view.add_child(holder)
		holder.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	else:
		_containers[view].add_child(holder)
	holder.add_child(control)
	control.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	_bleed(view, holder)
	control.visible = not _content_hidden
	var style := transition()
	control.modulate.a = 1.0
	if view != _top_view or style["type"] == "none" and not style["material"] or desktop and page in MODAL_PAGES:
		return
	animate(control.create_tween().set_parallel(true), control, style, true, _view_height(_top_view))
