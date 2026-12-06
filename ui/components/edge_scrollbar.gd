class_name EdgeScrollbar extends Control

const WIDTH := 12.0
const HIT := 32.0
const EDGE_GAP := 10.0
const INSET := 6.0
const REACH := 2.0
const STEP := 160.0
const STEP_TIME := 0.2

var _scroll: SmoothScrollContainer
var _bar: VScrollBar
var _shown: Array = []

func _init(scroll: SmoothScrollContainer) -> void:
	_scroll = scroll
	top_level = true
	mouse_filter = Control.MOUSE_FILTER_STOP
	set_meta("_smooth_scroll_default_mouse_filter_set", true)

func _ready() -> void:
	_bar = _scroll.get_v_scroll_bar()
	_bar.self_modulate.a = 0.0
	_scroll.set_meta("edge_scrollbar", self)
	gui_input.connect(func(event: InputEvent):
		if _press_arrow(event):
			return
		if _scroll.input_handler:
			_scroll._scrollbar_input(event, true))
	mouse_entered.connect(func(): _scroll._mouse_on_scroll_bar(true))
	mouse_exited.connect(func(): _scroll._mouse_on_scroll_bar(false))

func _process(_delta: float) -> void:
	visible = _bar.visible and _scroll.is_visible_in_tree() and _scroll.vertical_scroll_mode != ScrollContainer.SCROLL_MODE_SHOW_NEVER
	if not visible:
		return
	var tint := Color.WHITE if _look().has("track") else _bar.modulate
	var depth := 0
	var node: Node = _scroll
	while node is CanvasItem:
		depth += node.z_index
		tint *= (node as CanvasItem).modulate
		node = node.get_parent()
	modulate = tint
	z_index = depth
	var rect := _scroll.get_global_rect()
	var frame := Main.frame_edge(_scroll)
	var right := maxf(frame.x - EDGE_GAP, frame.y + _width()) if rect.end.x >= frame.y - REACH else rect.end.x - INSET
	var reach := maxf(HIT, _width())
	global_position = Vector2(right - reach, _bar.global_position.y)
	size = Vector2(reach, _bar.size.y)
	var pointer := get_local_mouse_position() if _look().has("focus") else Vector2.ZERO
	var hovered := pointer if Rect2(Vector2.ZERO, size).has_point(pointer) else Vector2.ZERO
	var shown := [_bar.value, _bar.page, _bar.max_value, _look(), hovered, _dragging(), ThemeEngine.get_color(ThemeEngine.Colors.Foreground)]
	if shown != _shown:
		_shown = shown
		queue_redraw()

func _dragging() -> bool:
	return _scroll.input_handler != null and _scroll.input_handler.v_scrollbar_dragging

func _width() -> float:
	return _look().get("width", WIDTH)

func _look() -> Dictionary:
	return Themes.styles.get("scrollbar", {})

func _arrow_size() -> Vector2:
	var look := _look()
	if not look.has("arrow"):
		return Vector2.ZERO
	var texture: Texture2D = look["arrow"].texture
	return Vector2(_width(), _width() * texture.get_height() / texture.get_width())

func _press_arrow(event: InputEvent) -> bool:
	var tall := _arrow_size().y
	if not (event is InputEventMouseButton and event.pressed and event.button_index == MOUSE_BUTTON_LEFT):
		return false
	if event.position.y >= tall and event.position.y <= size.y - tall:
		return false
	var direction := 1.0 if event.position.y < tall else -1.0
	_scroll.scroll_y_to(_scroll.pos.y + direction * STEP, STEP_TIME)
	return true

func _draw() -> void:
	var total := _bar.max_value - _bar.min_value
	if total <= _bar.page or size.y <= _arrow_size().y * 2.0:
		return
	var look := _look()
	var width := _width()
	var arrow := _arrow_size()
	var lane := Rect2(size.x - width, arrow.y, width, size.y - arrow.y * 2.0)
	var style: StyleBox = look.get("box", _bar.get_theme_stylebox("grabber"))
	var length := clampf(lane.size.y * _bar.page / total, minf(maxf(style.get_minimum_size().y, width), lane.size.y), lane.size.y)
	var start := lane.position.y + (lane.size.y - length) * (_bar.value - _bar.min_value) / (total - _bar.page)
	var grabber := Rect2(lane.position.x, start, width, length)
	if look.is_empty():
		draw_style_box(style, grabber)
		return
	texture_filter = look["filter"]
	if look.has("track"):
		draw_style_box(look["track"], lane)
	if look.has("arrow"):
		draw_texture_rect(look["arrow"].texture, Rect2(Vector2(lane.position.x, 0.0), arrow), false)
		draw_texture_rect(look["arrow"].texture, Rect2(Vector2(lane.position.x, size.y - arrow.y), Vector2(arrow.x, -arrow.y)), false)
	if look.has("focus") and (_dragging() or grabber.has_point(get_local_mouse_position())):
		style = look["focus"]
	style.modulate_color = ThemeEngine.get_color(ThemeEngine.Colors.Foreground) if look["modulate"] else Color.WHITE
	draw_style_box(style, grabber)
