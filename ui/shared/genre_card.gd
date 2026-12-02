class_name GenreCard extends NariButton

const FAMILIES := ["Blue", "Pink", "Teal", "Orange", "Purple", "Lime", "Cyan", "Red", "Indigo", "Green", "Yellow"]

@onready var art: Control = %Art

func show_genre(genre: String, index: int) -> void:
	var family: String = FAMILIES[index % FAMILIES.size()]
	text = genre
	bg_color = ThemeEngine.Colors[family + "Bg"]
	gradient_color = ThemeEngine.Colors[family + "Gradient"]
	fg_color = ThemeEngine.Colors[family + "Fg"]
	var found: Dictionary = await MediaPlayer.search("", {"genre": genre})
	var tracks: Array = found.get("tracks", [])
	if tracks.is_empty() or not is_inside_tree():
		return
	var cover := MediaPlayer.cover_of(tracks[0])
	art.show_cover(cover[0], cover[1])
	art.show()
