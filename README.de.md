<div align="center">

<img src="assets/icon.png" alt="" width="96">

# Vincents Besen

**Ein kostenloser, quelloffener Cleaner für Windows, der dir alles zeigt, bevor er etwas ändert.**

[![Release](https://img.shields.io/github/v/release/ventixderechte/vincents-besen-Windows-Util-Tool?color=0B7683)](https://github.com/ventixderechte/vincents-besen-Windows-Util-Tool/releases/latest)
[![CI](https://github.com/ventixderechte/vincents-besen-Windows-Util-Tool/actions/workflows/ci.yml/badge.svg)](https://github.com/ventixderechte/vincents-besen-Windows-Util-Tool/actions/workflows/ci.yml)
![Windows 11](https://img.shields.io/badge/Windows-11-1F62C4)
![Rust](https://img.shields.io/badge/Rust-B4501A)
[![GPL-3.0](https://img.shields.io/badge/license-GPL--3.0-6B42C8)](LICENSE)

### [⬇ Setup herunterladen](https://github.com/ventixderechte/vincents-besen-Windows-Util-Tool/releases/latest/download/Vincents-Besen-Setup.exe)

[Alle Downloads und Quellcode](https://github.com/ventixderechte/vincents-besen-Windows-Util-Tool/releases/latest) · [English version](README.md)

<img src="assets/screenshots/de/overview.png" alt="Übersicht mit allen Bereichen" width="820">

</div>

Vincents Besen räumt auf, findet Platzfresser, macht Windows ruhiger und zeigt, welche Dienste Leistung ziehen. Die App ist in Rust geschrieben, braucht keine Zusatzprogramme und spricht Deutsch und Englisch.

<table>
<tr>
<td width="50%"><img src="assets/screenshots/de/junk.png" alt="Datenmüll: sehen, was gefunden wurde, und auswählen"><br><sub>Datenmüll: sehen, was gefunden wurde, und auswählen</sub></td>
<td width="50%"><img src="assets/screenshots/de/confirm.png" alt="Ohne deine Bestätigung wird nichts gelöscht"><br><sub>Ohne deine Bestätigung wird nichts gelöscht</sub></td>
</tr>
<tr>
<td width="50%"><img src="assets/screenshots/de/tweaks.png" alt="Tweaks: Windows entrümpeln und fit fürs Spielen machen"><br><sub>Tweaks: Windows entrümpeln und fit fürs Spielen machen</sub></td>
<td width="50%"><img src="assets/screenshots/de/scanner.png" alt="Dienste-Scanner: Was zieht gerade Leistung?"><br><sub>Dienste-Scanner: Was zieht gerade Leistung?</sub></td>
</tr>
</table>

## Installieren

1. Lade [Vincents-Besen-Setup.exe](https://github.com/ventixderechte/vincents-besen-Windows-Util-Tool/releases/latest/download/Vincents-Besen-Setup.exe) herunter.
2. Öffne die Datei und bestätige die Frage von Windows.
3. Fertig. Du findest die App im Startmenü und deinstallierst sie wie jede andere.

Das Setup baut GitHub aus dem Quellcode, den du hier siehst. Die Prüfsumme liegt im [Release](https://github.com/ventixderechte/vincents-besen-Windows-Util-Tool/releases/latest) daneben.

## Was sie kann

| Seite | Was du dort tun kannst | Löscht sie? |
|---|---|---|
| **Übersicht** | Sehen, wie voll deine Laufwerke sind | Nein |
| **Datenmüll** | Temporäre Dateien, Absturzabbilder, Grafik-Caches und Papierkorb finden | Ja, was du auswählst |
| **Browser** | Caches von Chrome, Edge, Firefox, Brave, Opera und Vivaldi leeren, getrennt nach Profil | Ja, was du auswählst |
| **Speicheranalyse** | Sehen, welche Ordner und Dateien den Platz belegen, und Dateien nach Art, Alter und Größe finden | Nein |
| **Duplikate** | Fotos, Videos, Musik, Dokumente und Archive mit gleichem Inhalt finden | Nur in den Papierkorb |
| **Programmreste** | Ordner finden, die entfernte Programme vielleicht zurückgelassen haben | Nein |
| **Autostart** | Sehen, was mit Windows startet und wer es signiert hat | Nein |
| **Privatsphäre** | Die Liste „Zuletzt verwendet“ von Windows leeren | Leert die Liste, nicht deine Dateien |
| **Tweaks** | Nachrichten und Vorschläge ausblenden, verzichtbare Dienste abschalten, vorinstallierte Apps entfernen, Windows fürs Spielen einstellen | Entfernt die Apps, die du auswählst |
| **Dienste-Scanner** (unter *Tweaks*) | Misst, welche Dienste im Hintergrund gerade Prozessor, Speicher und Daten verbrauchen und von wem sie stammen | Nein |
| **System** | Angaben zu Windows und deiner Hardware sehen | Nein |

## Worauf du dich verlassen kannst

- **Du entscheidest.** Du siehst zuerst das Ergebnis, wählst aus und bestätigst. Nichts läuft automatisch.
- **Deine Passwörter sind tabu.** Passwörter, Cookies und Verlauf deiner Browser werden weder gelesen noch gelöscht.
- **Alles bleibt auf deinem Computer.** Kein Internetzugriff, keine Telemetrie, kein Konto, keine Werbung, kein Hintergrunddienst.
- **Im Zweifel bleibt die Datei.** Was geöffnet, geschützt, nur in der Cloud oder seit der Suche verändert ist, wird übersprungen. Der Bericht sagt es dir.
- **Tweaks lassen sich zurücknehmen.** Schalter aus, und es gilt wieder der Standard von Windows. Entfernte Apps gibt es im Microsoft Store wieder, ihre Daten sind aber weg.
- **Nichts ist geraten.** Die Tweaks beruhen auf Dokumentation von Microsoft. Einzige Ausnahme ist das Entfernen der Nachrichten- und Widgets-App, weil Windows den dokumentierten Schalter ablehnt. Wovon Microsoft abrät, etwa SysMain oder Fehlerberichte abzuschalten, wird nicht angeboten.
- **Ehrliche Ergebnisse.** Nach jedem Tweak liest die App die Einstellung zurück. Hat Windows sie abgelehnt, sagt sie es dir.
- **Keine Wundermittel.** Registry Cleaner, RAM Booster und Driver Updater fehlen mit Absicht.

## Bevor du sie benutzt

- **Dateien aus „Datenmüll“ und „Browser“ werden endgültig gelöscht.** Sie kommen nicht in den Papierkorb.
- Getestet ist nur **Windows 11 (64 Bit)** mit NTFS-Laufwerken. Windows 10 sollte gehen, wurde aber nicht ausprobiert.
- Drei Bereiche (Windows-Temp, Windows-Fehlerberichte, Bluescreen-Abbilder) und die meisten Tweaks brauchen Administratorrechte und gehen nur, wenn die App unter `Programme` installiert ist. Das erledigt das Setup. **Noch nicht jeder Tweak wurde auf einem echten Computer ausprobiert**, sondern nur in automatischen Tests.
- Viele dieser Tweaks beschreibt Microsoft nur für Windows Pro. Auf Windows Home bewirken einzelne vielleicht nichts.
- Das Programm ist nicht signiert. Windows zeigt „Unbekannter Herausgeber“, und SmartScreen kann warnen. Ist Smart App Control eingeschaltet, blockiert es das Programm.
- Wie es in der Lizenz steht: ohne Gewähr. Sichere Dateien, die dir wichtig sind.

## Gut zu wissen

**Sprache:** Die App richtet sich nach Windows. Unter *Einstellungen* kannst du zwischen Deutsch und Englisch wechseln, ebenso zwischen Hell und Dunkel.

**Bereiche sperren:** Benutzt noch jemand den Computer, halte Strg+Alt und klicke mit der rechten Maustaste auf einen Bereich. Genauso entsperrst du ihn. Das schützt vor Versehen und ist kein Passwort.

**Deine Daten:** Einstellungen, ein kurzer Verlauf (nur Zahlen, keine Dateinamen) und Protokolle liegen in `%LOCALAPPDATA%\VincentsBesen`. Willst du alles entfernen, lösche diesen Ordner.

## Selbst bauen

Du brauchst [Rust](https://rustup.rs/) (die passende Version wird automatisch installiert) und die [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) mit „Desktopentwicklung mit C++“. Starte dann im Ordner des Quellcodes:

```powershell
cargo run --release          # baut und startet die App
tools\Build-Setup.ps1        # baut das Setup, braucht Inno Setup 7
tools\Install.cmd            # oder installiert ohne Setup, -Remove entfernt es wieder
```

## Roadmap

Was als Nächstes geplant ist, steht in der [Roadmap](ROADMAP.de.md).

## Über das Projekt

Diese App wurde **mit [Claude](https://claude.com/claude-code) gemacht**, der KI von Anthropic: Ich habe beschrieben, was ich möchte, und die Entscheidungen getroffen. Code, Tests und Texte hat Claude geschrieben.

Es ist mein erstes öffentliches Repository und ein Hobby. **Regelmäßige Updates gibt es nicht.** Ich arbeite ab und zu daran, wenn ich Zeit habe, Antworten können also dauern. Du darfst es gern kopieren und darauf aufbauen.

## Dank

Die Idee für die Tweaks stammt von [WinUtil](https://github.com/ChrisTitusTech/winutil) von Chris Titus Tech (MIT-Lizenz). Code wurde nicht übernommen.

## Lizenz

[GNU General Public License, Version 3](LICENSE) oder neuer. Die Oberfläche nutzt [Slint](https://slint.dev/) unter der GPL Version 3.
