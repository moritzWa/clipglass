# Clipglass: Launch-Paket

**Status: Quellcode öffentlich. MIT-Lizenz und signierte, notarierte Downloads am 26. November 2026 ausdrücklich freigegeben. Nur der Post bleibt Entwurf.**

## Zur Prüfung

- [README](../../README.md)
- [Installationsanleitung](../INSTALL.md)
- [Testumfang und Messwerte](../TESTING.md)
- [Demo](../media/clipglass-demo.mp4) und Screenshots unter `docs/media/`
- [Demo-Inhalt und Herkunft der Testdaten](DEMO.md)
- [Kurzer Post-Entwurf](POST-DRAFT.md)
- [MIT-Lizenz](../../LICENSE)
- [Release-Anleitung](../RELEASING.md)

Die Demo verwendet ausschließlich generierte Texte, Links und Bilder in einer
isolierten macOS-VM. Persönliche History, Raycast-Daten, echte Screenshots und
Zugangsdaten gehören nicht in das Launch-Paket.

## Veröffentlichung

- Öffentliche Quellcode-URL: https://github.com/moritzWa/clipglass.
- [Downloads und Prüfsummen](https://github.com/moritzWa/clipglass/releases).
- Lizenz: MIT. Quellcode und Downloads sind für andere Nutzer bestimmt.
- Die App-Downloads benötigen macOS 26+ und Apple Silicon. Ein Homebrew-Paket
  und automatische Updates sind nicht enthalten.
- Die Entwicklungsgrenzen im README beibehalten. Besonders wichtig sind das
  mögliche globale Shortcut-Konflikte, unverschlüsselte History und unvollständige
  Passwortmanager-Ausnahmen.
- Vor jedem Release Audit, Signatur, Apple-Notarisierung, angeheftetes Ticket
  und Gatekeeper-Prüfung durchführen. Die Schritte stehen in RELEASING.md.

Der Repo-Name bleibt unverändert. Es wurde kein Post veröffentlicht oder eingeplant.

Die ältere Demo ist 36 Sekunden lang und hat keine Audiospur. Sie zeigt OCR-Suche,
Bild-Zoom, Code-Vorschau und Mehrfach-Paste in der echten App. Alle 20 Unit-Tests
bestanden; ein expliziter Benchmark blieb wie vorgesehen übersprungen. Die
Demo-Prozesse wurden beendet, die VM gestoppt und ihre Lease freigegeben.

## Audit

`scripts/audit-launch.py` prüft alle erreichbaren Git-Blobs auf typische
Secret-Muster, persönliche Home-Pfade, E-Mail-Adressen und verdächtige
Datenbank-/Schlüssel-/Log-Dateien. Treffer werden nur als Regel und Dateiname
ausgegeben, nicht mit dem gefundenen Inhalt. Das ist eine heuristische Prüfung,
kein Beweis, dass sämtliche denkbaren Geheimnisse ausgeschlossen sind.

Der erste Audit des bisherigen Standes `242d21e` umfasste neun Commits und 58
verschiedene Blobs. Er ergab keine Treffer und keine solchen Datendateien.
Private Clipboard-Daten liegen außerhalb dieses Repos. Alte Commits enthalten
Entwicklungsnotizen und persönliche Shortcut-Konfigurationen, aber im geprüften
Stand keine importierte History oder echten Screenshot-Dateien.
