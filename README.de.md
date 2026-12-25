# Vincents Besen

**Ein kostenloser, quelloffener Cleaner für Windows, der dir alles zeigt, bevor er etwas löscht.**

[English version](README.md)

Die App ist in Rust geschrieben, braucht keine Zusatzprogramme und spricht Deutsch und Englisch.

![Suchergebnis auf der Seite „Datenmüll“, englische Oberfläche](assets/screenshots/junk-files.png)

## Was sie kann

| Seite | Was du dort tun kannst | Löscht sie? |
|---|---|---|
| **Übersicht** | Sehen, wie voll deine Laufwerke sind | Nein |
| **Datenmüll** | Temporäre Dateien, Absturzabbilder, Grafik-Caches und Papierkorb finden | Ja, was du auswählst |
| **Browser** | Caches von Chrome, Edge, Firefox, Brave, Opera und Vivaldi leeren, getrennt nach Profil | Ja, was du auswählst |
| **Speicheranalyse** | Sehen, welche Ordner und Dateien den Platz belegen | Nein |
| **Duplikate** | Fotos, Videos, Musik, Dokumente und Archive mit gleichem Inhalt finden | Nur in den Papierkorb |
| **Programmreste** | Ordner finden, die entfernte Programme vielleicht zurückgelassen haben | Nein |
| **Autostart** | Sehen, was mit Windows startet und wer es signiert hat | Nein |
| **Privatsphäre** | Die Liste „Zuletzt verwendet“ von Windows leeren | Leert die Liste, nicht deine Dateien |
| **System** | Angaben zu Windows und deiner Hardware sehen | Nein |

## Worauf du dich verlassen kannst

- **Du entscheidest.** Du siehst zuerst das Ergebnis, wählst aus und bestätigst. Nichts läuft automatisch.
- **Deine Passwörter sind tabu.** Passwörter, Cookies und Verlauf deiner Browser werden weder gelesen noch gelöscht.
- **Alles bleibt auf deinem Computer.** Kein Internetzugriff, keine Telemetrie, kein Konto, keine Werbung, kein Hintergrunddienst.
- **Im Zweifel bleibt die Datei.** Was geöffnet, geschützt, nur in der Cloud oder seit der Suche verändert ist, wird übersprungen. Der Bericht sagt es dir.
- **Keine Wundermittel.** Registry Cleaner, RAM Booster und Driver Updater fehlen mit Absicht.

![Bestätigung vor dem Löschen, englische Oberfläche](assets/screenshots/confirmation.png)

## Bevor du sie benutzt

- **Dateien aus „Datenmüll“ und „Browser“ werden endgültig gelöscht.** Sie kommen nicht in den Papierkorb.
- Getestet ist nur **Windows 11 (64 Bit)** mit NTFS-Laufwerken. Windows 10 sollte gehen, wurde aber nicht ausprobiert.
- Drei Bereiche (Windows-Temp, Windows-Fehlerberichte, Bluescreen-Abbilder) brauchen Administratorrechte und gehen nur, wenn die App unter `Programme` installiert ist. Dafür gibt es automatische Tests, **mit einer echten Windows-Abfrage wurde es noch nicht ausprobiert**.
- Das Programm ist nicht signiert, deshalb kann Windows SmartScreen warnen.
- Wie es in der Lizenz steht: ohne Gewähr. Sichere Dateien, die dir wichtig sind.

## Loslegen

Du baust die App selbst. Dafür brauchst du:

1. [Rust](https://rustup.rs/) (die passende Version wird automatisch installiert)
2. [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) mit „Desktopentwicklung mit C++“

Lade dann dieses Repository herunter, öffne im Ordner ein Terminal und starte:

```powershell
cargo run --release
```

Das fertige Programm ist `target\release\vincents-besen.exe`, eine einzelne Datei, die allein läuft.

Für die Bereiche mit Administratorrechten installierst du es danach. Das kopiert das Programm nach `Programme` und legt einen Eintrag im Startmenü an:

```powershell
tools\Install.cmd
tools\Install.cmd -Remove   # entfernt es wieder
```

**Sprache:** Die App richtet sich nach Windows. Unter *Einstellungen* kannst du zwischen Deutsch und Englisch wechseln.

**Deine Daten:** Einstellungen, ein kurzer Verlauf (nur Zahlen, keine Dateinamen) und Protokolle liegen in `%LOCALAPPDATA%\VincentsBesen`. Willst du alles entfernen, lösche diesen Ordner.

## Über das Projekt

Diese App wurde **mit [Claude](https://claude.com/claude-code) gemacht**, der KI von Anthropic: Ich habe beschrieben, was ich möchte, und die Entscheidungen getroffen. Code, Tests und Texte hat Claude geschrieben.

Es ist mein erstes öffentliches Repository und ein Hobby. **Regelmäßige Updates gibt es nicht.** Ich arbeite ab und zu daran, wenn ich Zeit habe, Antworten können also dauern. Du darfst es gern kopieren und darauf aufbauen.

## Lizenz

[GNU General Public License, Version 3](LICENSE) oder neuer. Die Oberfläche nutzt [Slint](https://slint.dev/) unter der GPL Version 3.
