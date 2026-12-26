# Roadmap

[English version](ROADMAP.md)

Ideen für die nächsten Versionen. Termine gibt es nicht, weil das ein Hobbyprojekt ist, und die Reihenfolge kann sich ändern. Was abgehakt ist, ist fertig. Das Neueste steht zuerst im Quellcode und kommt mit dem nächsten Release.

Was so bleibt: Eine Suche sieht nur nach, du entscheidest, was weg kann, und ohne deine Bestätigung wird nichts gelöscht.

## Speicheranalyse

- [x] Kacheldarstellung (Treemap) mit Unterordnern zum Öffnen
- [x] Liste der größten Dateien
- [x] Nach Dateityp filtern: Videos, Bilder, Musik, Archive, Programme, Dokumente
- [x] Nach letzter Änderung filtern: seit 3, 6 oder 12 Monaten unverändert
- [x] Nach Mindestgröße filtern
- [x] Filter kombinieren, zum Beispiel über 1 GB und seit sechs Monaten unverändert
- [x] Datei oder Ordner im Explorer zeigen
- [x] Alle Laufwerke zusammen analysieren
- [x] Übersichtlichere Kacheln, die bei großen Ordnern auch die Unterordner zeigen
- [x] Rechtsklick-Menü für Dateien und Ordner

## Duplikate

- [x] Mindestens eine Kopie jeder Datei bleibt immer erhalten
- [x] Gruppen, die am meisten Platz freigeben, stehen oben
- [x] Vorschau für Bilder und Videos
- [x] Alle Speicherorte einer Gruppe zusammen sehen
- [x] Vorschlagen, welche Kopien weg können: die älteste oder die neueste bleibt. Du entscheidest und bestätigst weiterhin selbst. Gruppen mit einem Sicherungsordner bleiben dir überlassen
- [x] Deutlich kennzeichnen, welche Kopie bleibt
- [x] Nach Ordnern ordnen
- [x] Dateityp, Änderungsdatum und Pfad der Kopien zeigen

## Autostart

- [x] Herausgeber und Signatur anzeigen
- [x] Ausgeschaltete Einträge anzeigen
- [x] Autostart-Seite der Windows-Einstellungen öffnen
- [x] Vollständigen Startbefehl mit Argumenten anzeigen
- [x] Nach Herkunft gruppieren: Registry, Autostart-Ordner, geplante Aufgaben und einmalige Starts
- [x] Aufgabenplanung für Einträge öffnen, die dorthin gehören
- [x] Unbekannte, nicht signierte und wirklich verdächtige Programme unterscheiden. Eine fehlende Signatur allein ist kein Risiko

Vorerst nicht geplant, weil wir keinen von Microsoft dokumentierten Weg gefunden haben: messen, wie lange Programme zum Starten brauchen, und Einträge in der App ein- und ausschalten. Dafür öffnet die Seite die Windows-Einstellungen.

## Übersicht und Bedienung

- [x] Belegter und freier Platz aller Laufwerke
- [x] Laufende Suche abbrechen
- [x] Letzte Reinigung anzeigen
- [ ] Ein Schnellscan für alle Bereiche. Er sieht nur nach und löscht nie
- [ ] Zusammenfassung der Ergebnisse: temporäre Dateien, Browser-Caches, Duplikate und andere große Posten
- [ ] Ergebnisse einteilen in sicher entfernbar, bitte prüfen und möglicherweise persönlich
- [ ] Vom Ergebnis direkt zur passenden Seite springen
- [ ] Zeigen, wann die letzte Analyse lief und was sie gefunden hat
- [ ] Verlauf aller Reinigungen mit Zeit, Bereichen, Dateianzahl und freigegebenem Platz
- [ ] Überall dieselbe Fortschrittsanzeige: aktueller Schritt, geprüfte Dateien und echter Fortschritt, wo er sich bestimmen lässt
- [ ] Dateien, Ordner und Dateiendungen dauerhaft ausschließen
- [ ] Einfachere Erklärungen und dasselbe Design auf jeder Seite

Hast du eine Idee oder einen Fehler gefunden? Schreib ein [Issue](https://github.com/ventixderechte/vincents-besen-Windows-Util-Tool/issues).
