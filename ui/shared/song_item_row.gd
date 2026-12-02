@tool
class_name SongItemRow extends SongItemCompact

const PANEL_STRIPE := 0.35

@onready var artist: NariLabel = %Artist
@onready var album: NariLabel = %Album
@onready var duration: NariLabel = %Duration
@onready var stripe: NariPanelContainer = %Stripe

var on_panel := false

func _ready() -> void:
	if on_panel:
		text_color = ThemeEngine.Colors.PanelFg
		for label: NariLabel in [artist, album, duration]:
			label.color = ThemeEngine.Colors.PanelFg
		stripe.bg_color = ThemeEngine.Colors.PanelGradient
		stripe.self_modulate.a = PANEL_STRIPE
	super()
	item_rect_changed.connect(_stripe)

func _stripe() -> void:
	var step := size.y + float(get_parent().get("separation"))
	stripe.visible = roundi(position.y / maxf(step, 1.0)) % 2 == 1

func _apply() -> void:
	super()
	artist.text = str(item.get("artist", ""))
	artist.visible = not artist.text.is_empty() or item.get("skeleton", false)
	album.text = str(item.get("album", ""))
	album.visible = item.has("album")
	duration.text = str(item.get("time", ""))
	duration.visible = item.has("time")
	for label: NariLabel in [artist, album, duration]:
		label.skeleton = item.get("skeleton", false)

func _refresh_like() -> void:
	super()
	liked.modulate.a = 1.0 if liked.visible else 0.0
	liked.visible = true
