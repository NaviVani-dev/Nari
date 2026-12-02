class_name TableColumns extends VBoxContainer

@onready var labels: Array[NariLabel] = [%Number, %Title, %Album, %Duration]
@onready var line: NariPanelContainer = %HeaderLine

func show_heads(heads: Array, on_panel: bool) -> void:
	if not is_node_ready():
		await ready
	for index in labels.size():
		labels[index].text = heads[index]
	labels[2].visible = not str(heads[2]).is_empty()
	labels[3].visible = not str(heads[3]).is_empty()
	var ink := ThemeEngine.Colors.PanelFg if on_panel else ThemeEngine.Colors.Foreground
	for label in labels:
		label.color = ink
	line.bg_color = ink
