<p align="center"><img src="assets/logo.png" width="112" alt=""></p>
<h1 align="center">Zack</h1>
<p align="center">Findet jede Datei, bevor du fertig getippt hast, und gibt Windows eine ruhigere Taskleiste.<br>Ein Programm mit 1,1 MB, keine Adminrechte, kein Hintergrunddienst.</p>
<p align="center"><a href="README.md">English</a> · Deutsch · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a></p>

<p align="center"><img src="assets/bar.png" width="900" alt="Zacks Taskleiste: drei Inseln aus Glas mit Apps, Musik und Punktmatrix-Uhr"></p>

## Was es kann

**Suche** (`Alt` + `Leertaste`): Dateien, Ordner und Apps auf allen Laufwerken. Tippe Teile des Namens in beliebiger Reihenfolge; auch die Ordner darüber zählen, `room mood` findet also `Bilder\Room\moodboard.jpg`. `Enter` öffnet, `Strg` + `Enter` zeigt den Ordner, `Strg` + `C` kopiert den Pfad, `Tab` wechselt den Filter.

<p align="center"><img src="assets/search.png" width="560" alt="Suchfenster mit Treffern für das Wort mood"></p>

**Schnelleinstellungen** (`Alt` + `Umschalt` + `Leertaste`): Lautstärke, Ausgabegerät, Mikrofon, Helligkeit, WLAN, Bluetooth, dunkler Modus, wach bleiben, Mediensteuerung, Sperren und Ausschalten.

**Eigene Taskleiste** (wenn du willst): ersetzt die Windows-Taskleiste auf allen Monitoren.

- Unten oder oben.
- Mit eigenem Platz, schwebend über deinen Fenstern oder versteckt, bis die Maus den Bildschirmrand berührt.
- Übernimmt deine angehefteten Apps. Klick wechselt oder minimiert, Mittelklick öffnet ein neues Fenster, Rechtsklick zeigt mehr.
- Deine alte kommt sofort zurück, wenn du sie ausschaltest oder Zack beendest, selbst wenn Zack abgeschossen wird.

**Die Windows-Taste** öffnet auf Wunsch Zack statt des Startmenüs. `Win` + `E` und alle anderen Kürzel gehen weiter.

**Der Hub**: Musik mit Cover und Position, dazu ein Timer. Er öffnet sich über die Taskleiste oder wenn du oben die Mitte des Bildschirms berührst. Von dort, oder indem du den Namen in die Suche tippst, kommst du zu:

<p align="center"><img src="assets/music.png" width="420" alt=""> <img src="assets/timer.png" width="420" alt=""></p>

| | |
|---|---|
| **Wochenplan** | Karten für jeden Tag. Verschieben, Bild daraufziehen, Fortschritt in vier Schritten abhaken. |
| **Downloader** | Link einfügen, Qualität oder nur den Ton wählen. *Für den Schnitt* bevorzugt Formate, die jedes Schnittprogramm öffnet. |
| **Board** | Skizzieren, Notizen schreiben, Bilder ablegen. |

<p align="center"><img src="assets/planner.png" width="420" alt=""> <img src="assets/downloader.png" width="300" alt=""></p>
<p align="center"><img src="assets/board.png" width="640" alt=""></p>

## Installieren

1. Lade `ZackSetup.exe` von der [neuesten Version](../../releases/latest).
2. Starte sie und wähle Sprache, Tastenkürzel und ob Zack die Taskleiste ersetzen soll. Alles lässt sich später ändern.

Das Programm ist noch nicht signiert, daher warnt Windows SmartScreen eventuell: *Weitere Informationen*, dann *Trotzdem ausführen*. Prüfsummen liegen jeder Version bei.

**Updates.** Gibt es eine neue Version, bietet ein kleines Fenster sie an. Ein Klick auf *Jetzt aktualisieren* lädt sie, vergleicht die Prüfsumme und startet Zack mit deinen Einstellungen neu. In den Einstellungen lässt sich das abschalten.

**Deinstallieren.** Über den Knopf in Zacks Einstellungen oder wie jede andere App in den Windows-Einstellungen; Wochenplan und Board bleiben in `%APPDATA%\Zack`.

Lieber ohne Installation? `zack-portable.exe` läuft von überall. Braucht Windows 10 oder 11, 64 Bit. Sprachen: Englisch, Deutsch, Spanisch, Französisch.

<p align="center"><img src="assets/settings.png" width="400" alt="Einstellungen mit Sprache, Tastenkürzeln und Taskleiste"> <img src="assets/panel.png" width="300" alt="Schnelleinstellungen mit Uhr, Schaltern, Reglern und Mediensteuerung"></p>

## Gut zu wissen

- **Privatsphäre.** Keine Telemetrie. Zack geht nur online, wenn du im Web suchst, den Downloader benutzt oder nach Updates suchen lässt: Dann fragt es einmal am Tag bei GitHub nach der neuesten Versionsnummer und schickt nichts über dich oder deinen PC mit. Für die Windows-Taste prüft eine Tastaturabfrage genau eine Sache: wurde sie allein gedrückt. Nichts wird gespeichert, siehe [`winkey.rs`](src/sys/winkey.rs).
- **Die Windows-Taste** öffnet weiter das Startmenü, solange ein Programm mit Adminrechten vorne ist.
- **Symbole anderer Programme** (neben der Windows-Uhr) bleiben in der Windows-Taskleiste. Der kleine Pfeil in Zacks Leiste zeigt sie kurz an.
- **Der Downloader** braucht [yt-dlp](https://github.com/yt-dlp/yt-dlp), das nicht enthalten ist; ein Knopf installiert es mit winget. Lade nur, was du laden darfst.
- Gesucht wird in Namen, nicht im Inhalt der Dateien. Netzwerk- und USB-Laufwerke fehlen im Index.
- Die Fenster funktionieren noch nicht mit Screenreadern. Hilfe ist willkommen.

Messwerte, Technik und Bauanleitung stehen in der [englischen Fassung](README.md). Lizenz: [MIT](LICENSE)
