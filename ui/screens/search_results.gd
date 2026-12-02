extends Page

const SECTION := preload("res://ui/shared/DiscoverSection.tscn")
const SEARCH_ICON := preload("res://assets/icons/search.svg")
const IDLE := [SEARCH_ICON, "Search your favorite songs", "Find any song, album or artist in your music"]
const NOTHING := [SEARCH_ICON, "No results", "Try other words or check the spelling"]
const TOP_RESULTS := 12
const GENRE_CARD := preload("res://ui/shared/GenreButton.tscn")
const CARD_WIDTH := 560.0

@onready var sections: VBoxContainer = %Sections
@onready var empty: EmptyMessage = %Empty
@onready var browse: VBoxContainer = %Browse
@onready var categories: GridContainer = %Categories

func _ready() -> void:
	var query := str(data.get("query", "")).strip_edges()
	var filters: Dictionary = data.get("filters", {})
	empty.show_message(IDLE if query.is_empty() else NOTHING)
	if query.is_empty() and filters.is_empty():
		_browse()
		return
	empty.visible = false
	var found: Dictionary = await MediaPlayer.search(query, filters)
	if not is_inside_tree():
		return
	var tracks: Array = found.get("tracks", [])
	var specs: Array = [
		{"title": "Top Results", "kind": "quick_picks", "items": tracks.slice(0, TOP_RESULTS)},
		{"title": "Artists", "kind": "artists", "items": found.get("artists", [])},
		{"title": "Albums", "kind": "albums", "items": found.get("albums", [])},
		{"title": "Playlists", "kind": "playlists", "items": found.get("playlists", [])},
		{"title": "Songs", "kind": "quick_picks", "items": tracks.slice(TOP_RESULTS)},
	]
	for spec: Dictionary in specs:
		if spec.items.is_empty():
			continue
		var section: DiscoverSection = SECTION.instantiate()
		sections.add_child(section)
		section.show_section(spec, spec.items)
	empty.visible = sections.get_child_count() == 0

func _browse() -> void:
	categories.resized.connect(func(): categories.columns = maxi(1, int(categories.size.x / CARD_WIDTH)))
	var names: Array = await MediaPlayer.get_genres()
	if not is_inside_tree() or names.is_empty():
		return
	empty.visible = false
	browse.visible = true
	for index in names.size():
		var card: GenreCard = GENRE_CARD.instantiate()
		var genre := str(names[index])
		card.pressed.connect(Main.change_page.bind(Main.Pages.Search, {"filters": {"genre": genre}}))
		categories.add_child(card)
		card.show_genre(genre, index)

func focus_content() -> void:
	if browse.visible and categories.get_child_count() > 0:
		categories.get_child(0).grab_focus()
		return
	for section: DiscoverSection in sections.get_children():
		var first := section.first_item()
		if first:
			first.grab_focus()
			return
