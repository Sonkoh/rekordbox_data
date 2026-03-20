# rkbx_link (minimal)

Fork mínimo para leer Rekordbox y emitir estado de decks en JSON continuo.

## Qué hace
- Lee desde memoria de Rekordbox:
  - track cargado (`title`, `artist`, `album`)
  - posición reproducida (`elapsed_seconds`)
  - volumen por deck (`volume`, o `null` si el offset no lo soporta)
- Emite líneas JSON en stdout con formato:

```json
{"type":"deck_state","timestamp_ms":1773995120607,"decks":[{"deck":1,"title":"while you were sleeping","artist":"Skrillex, Virtual Riot, Nakeesha","album":"hit me where it hurts x","elapsed_seconds":204.784,"volume":null},{"deck":2,"title":"while you were sleeping","artist":"Skrillex, Virtual Riot, Nakeesha","album":"hit me where it hurts x","elapsed_seconds":205.953,"volume":null}]}
```

## Versiones soportadas
- `6.8.5`
- `7.2.2`

## Configuración
Editar `config`:

```txt
app.debug false
keeper.rekordbox_version 6.8.5
keeper.decks 2
monitor.interval_ms 200
```

## Ejecutar
1. Abre Rekordbox y carga tracks en los decks.
2. Ejecuta:

```bash
cargo run
```

El programa reconecta automáticamente si pierde acceso al proceso.
