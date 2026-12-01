extends Control

const APP_HINTS := preload("res://ui/shared/app_hints.gd")
const HEADER_ACTION := preload("res://ui/shared/HeaderAction.tscn")
const MAXIMIZE_ICON := preload("res://assets/icons/window_maximize.svg")
const RESTORE_ICON := preload("res://assets/icons/window_restore.svg")
const HIDDEN_PAGES := [Main.Pages.Welcome, Main.Pages.MiniPlayer]
const TITLELESS_PAGES := [Main.Pages.Album, Main.Pages.Playlist, Main.Pages.Artist, Main.Pages.NowPlaying]
const FILLED_MODES := [Window.MODE_MAXIMIZED, Window.MODE_FULLSCREEN, Window.MODE_EXCLUSIVE_FULLSCREEN]
const COMPACT_BELOW := 2400.0
const PILL_GAP := 28.0

@onready var sidebar: Control = %Sidebar
@onready var side_slot: Control = %SideSlot
@onready var side_panel: SidePanel = %SidePanel
@onready var right_separator: Control = %RightSeparator
@onready var back: NariButton = %Back
@onready var lyrics_toggle: NariButton = %LyricsToggle
@onready var queue_toggle: NariButton = %QueueToggle
@onready var maximize: NariButton = %Maximize
@onready var header: Control = %Header
@onready var title: NariLabel = %Title
@onready var subtitle: NariLabel = %Subtitle
@onready var actions: HBoxContainer = %Actions
@onready var page_area: Control = %PageArea
@onready var immersive: Control = %Immersive
@onready var _container: MarginContainer = get_parent().get_node(^"TopScreenContainer")

func _ready() -> void:
	Themes.add_part("sidebar", sidebar)
	Main.margins_changed.connect(_place, CONNECT_DEFERRED)
	Main.page_changed.connect(_on_page_changed)
	Main.header_changed.connect(_show_header)
	Main.side_panel_requested.connect(toggle_side_panel)
	side_panel.visibility_changed.connect(_sync_side)
	page_area.item_rect_changed.connect(_reserve, CONNECT_DEFERRED)
	resized.connect(_fit)
	back.pressed.connect(Main.go_back)
	%SidebarToggle.pressed.connect(func(): sidebar.visible = not sidebar.visible)
	%SettingsButton.pressed.connect(Main.change_page.bind(Main.Pages.Settings))
	%PanelToggle.pressed.connect(func(): toggle_side_panel(side_panel.tab))
	%Exit.pressed.connect(_exit_immersive)
	%ImmersiveDrag.gui_input.connect(_drag_window)
	lyrics_toggle.pressed.connect(toggle_side_panel.bind("lyrics"))
	queue_toggle.pressed.connect(toggle_side_panel.bind("queue"))
	%Minimize.pressed.connect(func(): get_window().mode = Window.MODE_MINIMIZED)
	maximize.pressed.connect(_toggle_maximized)
	%Close.pressed.connect(func(): get_tree().root.propagate_notification(NOTIFICATION_WM_CLOSE_REQUEST))
	%WindowControls.visible = SettingsManager.general.window_controls
	get_window().size_changed.connect(_paint_maximize)
	%Drag.gui_input.connect(_drag_window)
	_paint_maximize()
	_on_page_changed(Main.current_page, Main.current_data)

func _exit_tree() -> void:
	Main.set_desktop_reserve(Vector4.ZERO)

func toggle_side_panel(tab: String) -> void:
	if side_panel.visible and side_panel.tab == tab:
		side_panel.hide()
		return
	side_panel.show()
	side_panel.show_tab(tab)
	_sync_side()

func _sync_side() -> void:
	side_slot.visible = side_panel.visible
	right_separator.visible = side_panel.visible
	lyrics_toggle.indicator = side_panel.visible and side_panel.tab == "lyrics"
	queue_toggle.indicator = side_panel.visible and side_panel.tab == "queue"
	%PanelToggle.indicator = side_panel.visible
	_fit()

func _on_page_changed(page: Main.Pages, data: Dictionary) -> void:
	if page in Main.MODAL_PAGES:
		return
	_place()
	back.disabled = not Main.can_go_back()
	title.visible = not page in TITLELESS_PAGES
	title.text = ""
	_show_header()
	var text: String = "Home" if page == Main.Pages.Home else await APP_HINTS.title_of(page, data)
	if Main.current_page == page:
		title.text = text

func _show_header() -> void:
	subtitle.text = Main.header_subtitle
	subtitle.visible = title.visible and not subtitle.text.is_empty()
	UI.fill_actions(actions, Main.header_actions if Main.header_shown else [], HEADER_ACTION)
	header.visible = title.visible

func _fit() -> void:
	sidebar.compact = size.x - (side_slot.size.x if side_slot.visible else 0.0) < COMPACT_BELOW

func _place() -> void:
	visible = not Main.current_page in HIDDEN_PAGES
	immersive.visible = Main.current_page == Main.Pages.NowPlaying
	$Row.visible = not immersive.visible
	%WindowControls.reparent(%Bar if immersive.visible else %Toolbar, false)
	offset_bottom = -Main.hints_reserve[0] - PILL_GAP
	_reserve()

func _reserve() -> void:
	if not visible or immersive.visible:
		Main.set_desktop_reserve(Vector4.ZERO)
		return
	var area := page_area.get_global_rect()
	var box := _container.get_global_rect()
	var margins := Vector4(_container.get_theme_constant("margin_left"), _container.get_theme_constant("margin_top"), _container.get_theme_constant("margin_right"), _container.get_theme_constant("margin_bottom"))
	var wanted := Vector4(area.position.x - box.position.x, area.position.y - box.position.y, box.end.x - area.end.x, box.end.y - area.end.y)
	Main.set_desktop_reserve((wanted - margins + Main.desktop_reserve).max(Vector4.ZERO).round())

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
	if not (event is InputEventMouseButton and event.pressed and event.button_index == MOUSE_BUTTON_LEFT and get_window().borderless):
		return
	if event.double_click:
		_toggle_maximized()
	else:
		DisplayServer.window_start_drag(get_window().get_window_id())
