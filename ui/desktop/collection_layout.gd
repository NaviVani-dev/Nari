extends MarginContainer

const WHEEL := [MOUSE_BUTTON_WHEEL_UP, MOUSE_BUTTON_WHEEL_DOWN]

@onready var header: Control = %Header
@onready var table_head: Control = %TableHead
@onready var table_bg: Control = %TableBg
@onready var list_area: Control = %ListArea

var _list: FocusScroll
var _scrolls := false

func attach(list: FocusScroll, scrolls: bool) -> void:
	_list = list
	_scrolls = scrolls
	list.content_node.item_rect_changed.connect(_follow)
	header.resized.connect(_follow)
	header.gui_input.connect(_forward)
	_follow()

func _follow() -> void:
	var scroll := -_list.pos.y if _scrolls else 0.0
	header.offset_top = -scroll
	header.offset_bottom = -scroll
	table_bg.offset_top = table_head.position.y - scroll
	list_area.offset_top = 0.0 if _scrolls else header.size.y
	var top := int(header.size.y) if _scrolls else 0
	if _list.padding_top != top:
		_list.padding_top = top

func _forward(event: InputEvent) -> void:
	if event is InputEventMouseButton and event.button_index in WHEEL:
		_list._gui_input(event)
