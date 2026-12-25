# ECI ICC Profiles

These files are unmodified original profiles from the **European Color Initiative (ECI)**,
<https://eci.org>, and are subject to ECI terms (© European Color Initiative). They are
bundled as standard reference printing conditions for direct use in the software. For
production printing, load your own profile measured for the specific paper and press.

*Deutsche Fassung: [README.de.md](README.de.md).*

| File | Profile | Characterization | Source |
|---|---|---|---|
| `PSOcoated_v3.icc` | PSO Coated v3 | FOGRA51 · ISO 12647-2:2013, Premium Coated | ECI download `pso-coated_v3.zip` |
| `PSOuncoated_v3_FOGRA52.icc` | PSO Uncoated v3 | FOGRA52 · ISO 12647-2:2013, uncoated paper | ECI download `pso-uncoated_v3_fogra52.zip` |
| `eciCMYK_v2.icc` | eciCMYK v2 | FOGRA53/FOGRA59, media-neutral exchange space | ECI download `eci_cmyk_v2.zip` |

According to the ECI data sheet for PSO Coated v3: black start 10 %, TAC 300 %, maximum black 96 %.

The profiles are bundled because color-faithful RGB→CMYK conversion is impossible
without a characterized printing process. Custom profiles can be loaded in the GUI via
“Load custom CMYK profile…” or in the CLI via `--profile <path.icc>`.
