@tool
class_name ThinSlider extends Range

signal released

const GRABBER_RATIO := 3.0
const KEY_STEP := 0.05
const FOCUS_SCALE := 1.35
const BUFFERED_POLL := 0.25
const MIN_BUFFERED := 0.005
const LOADING_PULSE := 1.4
const LOADING_ALPHA := Vector2(0.4, 1.6)

@export var thickness: float = 8.0:
	set(v):
		thickness = v
		queue_redraw()
@export var vertical: bool = false:
	set(v):
		vertical = v
		queue_redraw()
@export var editable: bool = false:
	set(v):
		editable = v
		mouse_default_cursor_shape = Control.CURSOR_POINTING_HAND if v else Control.CURSOR_ARROW
@export var color: ThemeEngine.Colors = ThemeEngine.Colors.AccentFg:
	set(v):
		color = v
		queue_redraw()
@export_range(0.0, 1.0) var track_alpha: float = 0.3:
	set(v):
		track_alpha = v
		queue_redraw()
@export var grabber: Texture2D
@export var show_buffered: bool = false:
	set(v):
		show_buffered = v
		set_process(v and not Engine.is_editor_hint())

var _dragging := false
var _box := StyleBoxFlat.new()
var _grabber_raster: Texture2D
var _buffered := PackedVector2Array()
var _buffered_wait := 0.0
var _loading := false

func _ready() -> void:
	editable = editable
	value_changed.connect(queue_redraw.unbind(1))
	changed.connect(queue_redraw)
	focus_entered.connect(queue_redraw)
	focus_exited.connect(queue_redraw)
	if not Engine.is_editor_hint():
		InputGlyphs.mode_changed.connect(queue_redraw.unbind(1))
	ThemeEngine.follow(self, queue_redraw)
	show_buffered = show_buffered

func _process(delta: float) -> void:
	_buffered_wait -= delta
	if _buffered_wait <= 0.0:
		_buffered_wait = BUFFERED_POLL
		var ranges := MediaPlayer.get_buffered()
		if ranges != _buffered:
			_buffered = ranges
			queue_redraw()
	var loading := MediaPlayer.is_buffering()
	if loading or loading != _loading:
		_loading = loading
		queue_redraw()

func _draw() -> void:
	if ThemeEngine.current_theme == null:
		return
	var tint := ThemeEngine.get_color(color)
	var length := size.y if vertical else size.x
	var across := size.x if vertical else size.y
	var line := minf(thickness, across)
	var radius := line * 0.5
	var track := tint
	track.a *= track_alpha
	var fill := length * clampf(ratio, 0.0, 1.0)
	var base := Transform2D(-PI * 0.5, Vector2(0.0, length)) if vertical else Transform2D.IDENTITY
	var kind := "slider" if editable else "progress"
	var themed: Dictionary = Themes.bar_style(kind) if not Engine.is_editor_hint() else {}
	var handle: Texture2D = themed["grabber"].texture if themed.has("grabber") else grabber
	var textured := not Engine.is_editor_hint() and Themes.draw_bar(self, Rect2(0.0, (across - line) * 0.5, length, line), clampf(ratio, 0.0, 1.0), base, kind)
	draw_set_transform(Vector2.ZERO)
	if not textured:
		if _loading:
			var pulse := 0.5 + 0.5 * sin(Time.get_ticks_msec() * 0.001 * TAU / LOADING_PULSE)
			track.a *= lerpf(LOADING_ALPHA.x, LOADING_ALPHA.y, pulse)
		_bar(0.0, length, line, across, radius, track)
		if show_buffered:
			var loaded := tint
			loaded.a *= minf(track_alpha * 2.0, 1.0)
			for part: Vector2 in _buffered:
				if part.y - part.x >= MIN_BUFFERED:
					var from := length * clampf(part.x, 0.0, 1.0)
					var extent := maxf(length * clampf(part.y, 0.0, 1.0) - from, line)
					_bar(length - from - extent if vertical else from, extent, line, across, radius, loaded)
		if fill > 0.0:
			_bar(length - maxf(fill, line) if vertical else 0.0, maxf(fill, line), line, across, radius, tint)
	if not editable:
		return
	var grow := FOCUS_SCALE if has_focus() and not Engine.is_editor_hint() and InputGlyphs.navigating() else 1.0
	var at := length - fill if vertical else fill
	if not handle:
		draw_circle(Vector2(across * 0.5, at) if vertical else Vector2(at, across * 0.5), line * 1.4 * grow, tint, true, -1.0, true)
		return
	var height := line * GRABBER_RATIO * grow
	var width := height * handle.get_width() / maxf(handle.get_height(), 1.0)
	var along := clampf(at, width * 0.5, length - width * 0.5)
	_grabber_raster = Icon.rasterize(handle, self, Vector2(width, height))
	if vertical:
		draw_set_transform(Vector2(across * 0.5, along), PI * 0.5)
		draw_texture_rect(_grabber_raster, Rect2(-width * 0.5, -height * 0.5, width, height), false)
		draw_set_transform(Vector2.ZERO)
		return
	var screen := Icon.screen_transform(self)
	var corner := (screen * Vector2(along - width * 0.5, (across - height) * 0.5)).round()
	draw_texture_rect(_grabber_raster, Rect2(screen.affine_inverse() * corner, _grabber_raster.get_size() / screen.get_scale().abs()), false)

func _bar(start: float, extent: float, line: float, across: float, radius: float, tint: Color) -> void:
	_box.bg_color = tint
	_box.set_corner_radius_all(ceili(radius))
	var offset := (across - line) * 0.5
	draw_style_box(_box, Rect2(offset, start, line, extent) if vertical else Rect2(start, offset, extent, line))

func _gui_input(event: InputEvent) -> void:
	if not editable:
		return
	var pointer: bool = event is InputEventScreenTouch or event is InputEventMouseButton and event.button_index == MOUSE_BUTTON_LEFT
	if pointer:
		_dragging = event.is_pressed()
		if _dragging:
			_aim(event.position)
		else:
			released.emit()
		queue_redraw()
		accept_event()
	elif _dragging and (event is InputEventScreenDrag or event is InputEventMouseMotion):
		_aim(event.position)
		accept_event()
	elif not vertical and (event.is_action_pressed("ui_left") or event.is_action_pressed("ui_right")):
		nudge(1 if event.is_action_pressed("ui_right") else -1)
		accept_event()
	elif vertical and (event.is_action_pressed("ui_up") or event.is_action_pressed("ui_down")):
		nudge(1 if event.is_action_pressed("ui_up") else -1)
		accept_event()

func nudge(direction: int) -> void:
	value += (max_value - min_value) * KEY_STEP * direction
	released.emit()

func is_dragging() -> bool:
	return _dragging

func _aim(point: Vector2) -> void:
	var share := 1.0 - point.y / maxf(size.y, 1.0) if vertical else point.x / maxf(size.x, 1.0)
	value = lerpf(min_value, max_value, clampf(share, 0.0, 1.0))
