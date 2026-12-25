# ECI-ICC-Profile

[English](README.md) · [Deutsch](README.de.md)

Diese Dateien sind unveränderte Originalprofile der **European Color Initiative (ECI)**,
<https://eci.org>, und unterliegen den Bedingungen der ECI (© European Color Initiative).
Sie werden hier als Standard-Referenzdruckbedingungen für die direkte Verwendung in der
Software mitgeliefert. Für Produktionsdruck sollte das eigene, auf Papier und Maschine
gemessene Profil geladen werden.

| Datei | Profil | Charakterisierung | Bezug |
|---|---|---|---|
| `PSOcoated_v3.icc` | PSO Coated v3 | FOGRA51 · ISO 12647-2:2013, Premium Coated | ECI-Download `pso-coated_v3.zip` |
| `PSOuncoated_v3_FOGRA52.icc` | PSO Uncoated v3 | FOGRA52 · ISO 12647-2:2013, Naturpapier | ECI-Download `pso-uncoated_v3_fogra52.zip` |
| `eciCMYK_v2.icc` | eciCMYK v2 | FOGRA53/FOGRA59, medienneutraler Austauschraum | ECI-Download `eci_cmyk_v2.zip` |

Laut ECI-Infoblatt zu PSO Coated v3: Schwarzstart 10 %, TAC 300 %, maximales Schwarz 96 %.

Die Profile werden von der Software auch mitgeliefert, weil eine farbtreue
RGB→CMYK-Konvertierung ohne charakterisierten Druckprozess nicht möglich ist. Eigene
Profile können in der GUI unter „Load custom CMYK profile…“ oder in der CLI mit
`--profile <pfad.icc>` verwendet werden.
