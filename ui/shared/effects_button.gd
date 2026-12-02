@tool
class_name EffectsButton extends NariButton

const GAP := 12.0

@onready var popup: Control = $Popup
@onready var area: Control = %Area
@onready var locked: Control = %Locked
@onready var reset: NariButton = %Reset

func _ready() -> void:
	super()
	if Engine.is_editor_hint():
		return
	popup.add_to_group(SwipeDismiss.BLOCKERS)
	if Plugins.effects.is_empty():
		area.get_node("%PluginEffects").free()
	UI.pager_arrows(area.get_node("%Pages"), area.get_node("%LeftButton"), area.get_node("%RightButton"))
	reset.pressed.connect(MediaPlayer.reset_music_distortion)
	Plugins.output_changed.connect(_swap)
	_swap()
	pressed.connect(func(): _show(not popup.visible))
	popup.resized.connect(_place)
	set_process_input(false)
	tree_exiting.connect(_show.bind(false))
	_detach.call_deferred()

func _notification(what: int) -> void:
	if what == NOTIFICATION_PREDELETE and is_instance_valid(popup):
		popup.queue_free()
	elif what == NOTIFICATION_VISIBILITY_CHANGED and is_node_ready() and not Engine.is_editor_hint() and not is_visible_in_tree():
		_show(false)

func go_back() -> bool:
	if not popup.visible:
		return false
	_show(false)
	return true

func _detach() -> void:
	if is_inside_tree():
		popup.reparent(get_viewport(), false)

func _swap() -> void:
	var off := Plugins.is_output_connected()
	area.visible = not off
	locked.visible = off
	reset.visible = not off

func _input(event: InputEvent) -> void:
	var press: bool = (event is InputEventScreenTouch or event is InputEventMouseButton) and event.is_pressed()
	if press and not popup.get_global_rect().merge(_screen_rect()).has_point(event.position):
		_show(false)

func _screen_rect() -> Rect2:
	return get_global_transform() * Rect2(Vector2.ZERO, size)

func _place() -> void:
	var anchor := _screen_rect()
	var room := popup.get_viewport_rect().size
	popup.global_position = Vector2(clampf(anchor.get_center().x - popup.size.x * 0.5, 0.0, room.x - popup.size.x), anchor.position.y - popup.size.y - GAP)

func _show(shown: bool) -> void:
	if shown == popup.visible:
		return
	popup.visible = shown
	indicator = shown
	set_process_input(shown)
	if not shown:
		return
	popup.reset_size()
	_place()
	popup.modulate.a = 0.0
	popup.create_tween().tween_property(popup, "modulate:a", 1.0, 0.0 if Main.reduce_motion else Dialog.FADE)
