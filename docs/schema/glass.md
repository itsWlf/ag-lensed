# Glass

`surface.glass` names the medium after a surface.

| Value | Does |
|---|---|
| `"air"` | Sets air. |
| `"N-BK7"` | Names a glass of `CATALOG` in `core/glass.js`. |
| `{"n": 1.5168, "v": 64.17}` | Gives the index at 587.6 nm and the Abbe number. |
| `{"sellmeier": [B1, B2, B3, C1, C2, C3]}` | Gives Sellmeier coefficients, C in micrometers squared. |
