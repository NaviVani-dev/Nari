extends NariPanelContainer

@export var share := Vector2(0.7, 0.8)
@export var max_size := Vector2(2125, 1645)

func _ready() -> void:
	super()
	get_parent().resized.connect(_fit)
	_fit()

func _fit() -> void:
	var room: Vector2 = get_parent().size
	size = (room * share).min(max_size)
	position = ((room - size) * 0.5).round()
