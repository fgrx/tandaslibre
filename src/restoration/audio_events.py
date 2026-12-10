# The checkpoint uses its own label order. Select AudioSet classes by ID.
LABELS = {
    "speech": ("/m/09x0r", "/m/05zppz", "/m/02zsn", "/m/0ytgt"),
    "singing": ("/m/015lz1", "/t/dd00003", "/t/dd00004"),
    "music": ("/m/04rlf",),
    "small_room": ("/t/dd00125",),
    "echo": ("/m/01jnbd",),
    "reverb": ("/m/01b9nn",),
    "noise": ("/m/096m7z", "/m/07rgkc5", "/m/07rjwbb", "/m/0chx_", "/m/0cj0r"),
    "hum": ("/m/07rcgpl", "/m/06xkwv"),
    "crackle": ("/m/07pzfmf",),
    "distortion": ("/m/0g12c5",),
}


def event_columns(label_dict):
    by_id = {label: index for index, label in label_dict.items()}
    return {name: [by_id[label] for label in ids] for name, ids in LABELS.items()}
