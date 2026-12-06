extends Control

const APP_HINTS := preload("res://ui/shared/app_hints.gd")
const HEADER_ACTION := preload("res://ui/desktop/ToolbarAction.tscn")
const MAXIMIZE_ICON := preload("res://assets/icons/window_maximize.svg")
const RESTORE_ICON := preload("res://assets/icons/window_restore.svg")
const HIDDEN_PAGES := [Main.Pages.Welcome, Main.Pages.MiniPlayer]
const TITLELESS_PAGES := [Main.Pages.Album, Main.Pages.Playlist, Main.Pages.Artist, Main.Pages.NowPlaying]
const FILLED_MODES := [Window.MODE_MAXIMIZED, Window.MODE_FULLSCREEN, Window.MODE_EXCLUSIVE_FULLSCREEN]
const COMPACT_BELOW := 2400.0
const PILL_GAP := 28.0
const SIDEBAR_WIDTH := Vector2(400.0, 900.0)
const PANEL_WIDTH := Vector2(560.0, 1400.0)
const PANEL_SHARE := 0.45
const TOOL_BUTTON := preload("res://ui/desktop/ToolbarButton.tscn")
const MORE_ICON := preload("res://assets/icons/more.svg")
const PANEL_TABS := 5
const EDGE := 32.0

@onready var sidebar: Control = %Sidebar
@onready var sidebar_slot: RevealSlot = %SidebarSlot
@onready var side_slot: RevealSlot = %SideSlot
@onready var side_panel: SidePanel = %SidePanel
@onready var left_separator: Control = %LeftSeparator
@onready var right_separator: Control = %RightSeparator
@onready var back: NariButton = %Back
@onready var forward: NariButton = %Forward
@onready var maximize: NariButton = %Maximize
@onready var header: Control = %Header
@onready var title: NariLabel = %Title
@onready var actions: HBoxContainer = %Actions
@onready var page_area: Control = %PageArea
@onready var immersive: Control = %Immersive
@onready var _container: MarginContainer = get_parent().get_node(^"TopScreenContainer")
@onready var hints: Control = get_parent().get_node(^"AppHints")
@onready var pill_slot: Control = %PillSlot

var _pill_queued := false

func _ready() -> void:
	if Main.is_content_hidden():
		modulate.a = 0.0
		mouse_behavior_recursive = MOUSE_BEHAVIOR_DISABLED
		focus_behavior_recursive = FOCUS_BEHAVIOR_DISABLED
	Themes.add_part("sidebar", sidebar)
	Main.margins_changed.connect(_place, CONNECT_DEFERRED)
	Main.page_changed.connect(_on_page_changed)
	Main.header_changed.connect(_show_header)
	Main.side_panel_requested.connect(toggle_side_panel)
	left_separator.gui_input.connect(_resize_sidebar)
	right_separator.gui_input.connect(_resize_panel)
	page_area.item_rect_changed.connect(_reserve, CONNECT_DEFERRED)
	pill_slot.item_rect_changed.connect(_queue_pill)
	item_rect_changed.connect(_queue_pill)
	resized.connect(_fit)
	back.pressed.connect(Main.go_back)
	forward.pressed.connect(Main.go_forward)
	%SidebarToggle.pressed.connect(func(): sidebar_slot.set_shown(not sidebar_slot.shown))
	%SettingsButton.pressed.connect(Main.change_page.bind(Main.Pages.Settings))
	_build_panel_tabs()
	%Exit.pressed.connect(_exit_immersive)
	%ImmersiveDrag.gui_input.connect(_drag_window)
	%Minimize.pressed.connect(func(): get_window().mode = Window.MODE_MINIMIZED)
	maximize.pressed.connect(_toggle_maximized)
	%Close.pressed.connect(func(): get_tree().root.propagate_notification(NOTIFICATION_WM_CLOSE_REQUEST))
	SettingsManager.changed.connect(_on_setting)
	_show_window_controls()
	Main.window_resized.connect(_paint_maximize)
	%Drag.gui_input.connect(_drag_window)
	_paint_maximize()
	sidebar.wide_width = SettingsManager.general.sidebar_width
	side_panel.custom_minimum_size.x = SettingsManager.general.side_panel_width
	_on_page_changed(Main.current_page, Main.current_data)

func _on_setting(section: String, key: String, _value: Variant) -> void:
	if section == "general" and key in ["show_window_controls", "window_controls_left", "pill_position"]:
		_place()

func _show_window_controls() -> void:
	%WindowControls.visible = SettingsManager.general.show_window_controls and not _controls_in_pill()

func _controls_in_pill() -> bool:
	var where := SettingsManager.general.pill_position
	return not immersive.visible and hints.pill_height() > 0.0 and (where == "top" or where == "top_inline" and not side_slot.shown)

func _exit_tree() -> void:
	Main.set_desktop_reserve(Vector4.ZERO)
	hints.place_pill(Rect2())

func toggle_side_panel(tab: String) -> void:
	var closing := side_slot.shown and side_panel.tab == tab
	side_slot.set_shown(not closing)
	if not closing:
		side_panel.show_tab(tab)
	_mark_tabs()
	_fit()
	_place()

func _build_panel_tabs() -> void:
	var tabs := side_panel.tabs()
	var shown := tabs.slice(0, PANEL_TABS)
	for tab: Dictionary in shown:
		var button := _tool_button(tab["icon"], tab["title"], toggle_side_panel.bind(tab["key"]))
		button.set_meta(&"tabs", [tab["key"]])
	if tabs.size() > shown.size():
		var rest := tabs.slice(shown.size())
		var more := _tool_button(MORE_ICON, "More panels", _more_tabs.bind(rest))
		more.set_meta(&"tabs", rest.map(func(tab: Dictionary): return tab["key"]))
	_mark_tabs()

func _tool_button(icon: Texture2D, tip: String, action: Callable) -> NariButton:
	var button: NariButton = TOOL_BUTTON.instantiate()
	button.icon = icon
	button.tooltip_text = tip
	button.pressed.connect(action)
	%PanelTabs.add_child(button)
	return button

func _more_tabs(rest: Array) -> void:
	var menu := Dialog.menu("Panels")
	for tab: Dictionary in rest:
		menu.add_option(tab["title"], toggle_side_panel.bind(tab["key"]), tab["icon"])
	menu.popup()

func _mark_tabs() -> void:
	for button: NariButton in %PanelTabs.get_children():
		button.indicator = side_slot.shown and side_panel.tab in button.get_meta(&"tabs")

func _resize_sidebar(event: InputEvent) -> void:
	if _dragging(event):
		var width: float = left_separator.global_position.x + event.position.x - sidebar.global_position.x - left_separator.size.x * 0.5
		sidebar.wide_width = clampf(width, SIDEBAR_WIDTH.x, SIDEBAR_WIDTH.y)
	elif _released(event):
		SettingsManager.general.sidebar_width = sidebar.wide_width

func _resize_panel(event: InputEvent) -> void:
	if _dragging(event):
		var width: float = side_slot.get_global_rect().end.x - right_separator.global_position.x - event.position.x - right_separator.size.x * 0.5
		side_panel.custom_minimum_size.x = clampf(width, PANEL_WIDTH.x, minf(PANEL_WIDTH.y, size.x * PANEL_SHARE))
		_fit()
	elif _released(event):
		SettingsManager.general.side_panel_width = side_panel.custom_minimum_size.x

func _dragging(event: InputEvent) -> bool:
	return event is InputEventMouseMotion and event.button_mask & MOUSE_BUTTON_MASK_LEFT

func _released(event: InputEvent) -> bool:
	return event is InputEventMouseButton and event.button_index == MOUSE_BUTTON_LEFT and not event.pressed

func _on_page_changed(page: Main.Pages, data: Dictionary) -> void:
	if page in Main.MODAL_PAGES:
		return
	_place()
	back.disabled = not Main.can_go_back()
	forward.disabled = not Main.can_go_forward()
	title.visible = not page in TITLELESS_PAGES and page != Main.Pages.Home
	title.text = ""
	_show_header()
	var text: String = "Home" if page == Main.Pages.Home else await APP_HINTS.title_of(page, data)
	if Main.current_page == page:
		title.text = text

func _show_header() -> void:
	UI.fill_actions(actions, Main.header_actions if Main.header_shown else [], HEADER_ACTION)
	header.visible = title.visible

func _fit() -> void:
	sidebar.compact = size.x - (side_panel.custom_minimum_size.x if side_slot.shown else 0.0) < COMPACT_BELOW

func _place() -> void:
	visible = not Main.current_page in HIDDEN_PAGES
	var leaving := immersive.visible and Main.current_page != Main.Pages.NowPlaying
	immersive.visible = Main.current_page == Main.Pages.NowPlaying
	$Row.visible = not immersive.visible
	if leaving:
		_fade_in($Row)
	var where := SettingsManager.general.pill_position
	var inline := where.ends_with("_inline")
	var height: float = hints.pill_height()
	var gap := PILL_GAP if height > 0.0 else EDGE
	%WindowControls.reparent(%Bar if immersive.visible else %Toolbar, false)
	_show_window_controls()
	%Toolbar.reparent(%Main if inline else %Right, false)
	%Toolbar.get_parent().move_child(%Toolbar, 0)
	pill_slot.visible = inline and height > 0.0
	pill_slot.custom_minimum_size.y = height
	if pill_slot.get_parent() == %Main:
		%Main.move_child(pill_slot, 0 if where == "top_inline" else -1)
	$Row.offset_top = height + gap if where == "top" and height > 0.0 else 0.0
	offset_bottom = -Main.hints_reserve[0] - gap if where == "bottom" else -EDGE
	_reserve()
	_send_pill()

func _queue_pill() -> void:
	if _pill_queued:
		return
	_pill_queued = true
	_send_pill.call_deferred()

func _send_pill() -> void:
	_pill_queued = false
	var where := SettingsManager.general.pill_position
	if not visible or immersive.visible or where == "bottom":
		hints.place_pill(Rect2())
	elif where == "top":
		hints.place_pill(Rect2(global_position, Vector2(size.x, hints.pill_height())), true, _controls_in_pill())
	else:
		hints.place_pill(pill_slot.get_global_rect(), where == "top_inline", _controls_in_pill())

func _reserve() -> void:
	if not visible or immersive.visible or not Main.desktop:
		Main.set_desktop_reserve(Vector4.ZERO)
		return
	var area := page_area.get_global_rect()
	var box := _container.get_global_rect()
	var margins := Vector4(_container.get_theme_constant("margin_left"), _container.get_theme_constant("margin_top"), _container.get_theme_constant("margin_right"), _container.get_theme_constant("margin_bottom"))
	var wanted := Vector4(area.position.x - box.position.x, area.position.y - box.position.y, box.end.x - area.end.x, box.end.y - area.end.y)
	Main.set_desktop_reserve((wanted - margins + Main.desktop_reserve).max(Vector4.ZERO).round())

func _fade_in(control: Control) -> void:
	control.modulate.a = 0.0
	control.create_tween().tween_property(control, "modulate:a", 1.0, 0.0 if Main.reduce_motion else Main.TRANSITION_TIME)

func _exit_immersive() -> void:
	if not Main.go_back(true):
		Main.change_page(Main.Pages.Home)

func _toggle_maximized() -> void:
	var window := get_window()
	if window.mode in [Window.MODE_FULLSCREEN, Window.MODE_EXCLUSIVE_FULLSCREEN]:
		SettingsManager.general.window_mode = "windowed"
	else:
		window.mode = Window.MODE_WINDOWED if window.mode == Window.MODE_MAXIMIZED else Window.MODE_MAXIMIZED
	_paint_maximize.call_deferred()

func _paint_maximize() -> void:
	maximize.icon = RESTORE_ICON if get_window().mode in FILLED_MODES else MAXIMIZE_ICON

func _drag_window(event: InputEvent) -> void:
	if not (event is InputEventMouseButton and event.pressed and event.button_index in [MOUSE_BUTTON_LEFT, MOUSE_BUTTON_RIGHT] and get_window().borderless):
		return
	if event.button_index == MOUSE_BUTTON_RIGHT:
		Main.show_window_menu()
	elif event.double_click:
		_toggle_maximized()
	else:
		DisplayServer.window_start_drag(get_window().get_window_id())
