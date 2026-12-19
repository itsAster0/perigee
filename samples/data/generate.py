"""Writes cards.json. Deterministic: the same file every time."""
import json, pathlib, random

here = pathlib.Path(__file__).parent
corpus = {e["id"]: e["text"] for e in json.loads((here / "../../spikes/text-strings.json").read_text())}
TITLES = ["Morning shuttle", "Library hours", "Lab booking", "Exam timetable", "Lunch menu", "Sports day",
          "Maintenance notice", "Guest lecture", "Bus route change", "Club meeting"]
SENTENCES = ["The first departure is at 07:45 from the main gate.",
             "Doors open ten minutes before the session starts.",
             "Bring your identity card, because entry is checked at the desk.",
             "Seats are limited.",
             "The room has moved to the second floor of the west building, next to the stairs.",
             "Late requests are reviewed the following morning.",
             "Call the help desk if the page shows an old time.",
             "Nothing else changes this week."]
rng = random.Random(200)
mixed = [k for k in corpus if k != "latin-newline"]
cards = []
for i in range(1, 201):
    body = " ".join(rng.sample(SENTENCES, rng.randint(1, 3)))
    if i % 5 == 0:  # Every fifth card carries one corpus string, so all scripts appear twice.
        body = corpus[mixed[(i // 5 - 1) % len(mixed)]]
    cards.append({"id": i, "title": f"{TITLES[(i - 1) % len(TITLES)]} {i}", "body": body})
(here / "cards.json").write_text(json.dumps(cards, ensure_ascii=False, indent=1) + "\n")
