extends NariPanelContainer

const GROUP := &"modal_panel"

@export var share := Vector2(0.7, 0.8)
@export var max_size := Vector2(2125, 1645)

func _ready() -> void:
	super()
	get_parent().resized.connect(_fit)
	Main.margins_changed.connect(_fit)
	add_to_group(GROUP)
	offset_transform_enabled = true
	offset_transform_visual_only = true
	_fit()
	if not Main.modal_swap:
		_slide(true)

func leave(done: Callable) -> void:
	_slide(false).chain().tween_callback(done)

func _slide(entering: bool) -> Tween:
	var backdrop: Control = get_parent()
	var time := 0.0 if Main.reduce_motion else Dialog.FADE
	backdrop.modulate.a = 0.0 if entering else 1.0
	offset_transform_position.y = Dialog.SLIDE if entering else 0.0
	var tween := create_tween().set_parallel(true)
	tween.tween_property(backdrop, "modulate:a", 1.0 if entering else 0.0, time)
	tween.tween_property(self, "offset_transform_position:y", 0.0 if entering else Dialog.SLIDE, time).set_trans(Tween.TRANS_CUBIC).set_ease(Tween.EASE_OUT if entering else Tween.EASE_IN)
	return tween

func _fit() -> void:
	var room: Vector2 = get_parent().size - Vector2(0.0, Main.hints_reserve[0])
	size = (room * share).min(max_size)
	position = ((room - size) * 0.5).round()
	if SettingsManager.general.pill_position.begins_with("top"):
		position.y += Main.hints_reserve[0]
