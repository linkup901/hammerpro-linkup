[Documentation](../README.md) > Compiler > Compile workers

# Compile workers

A [batch compile](compile-window.md#batch-compile) can use more machines than this PC:

- **This PC**, with its **Parallel jobs**.
- **Other PCs on the network** that run `hammerpro --worker`.

Every worker is extra slots for the batch scheduler. The biggest maps go to the strongest machines (most cores per slot) and small maps fill the gaps. The unit of work is a whole map: one map compiles on one machine. Packing, copying into the game's maps folder and building cubemaps stay on this PC, one map at a time. If a worker drops out (network, crash, no answer for 90 seconds), its map is compiled again on this PC.

## What goes to a worker

The map is prepared on this PC exactly as for a local compile. Then Hammer Pro sends:

- the VMF (the prepared copy), its `.rad` file and its instance files;
- every material, texture, model and model part the map uses, the skybox, the detail sprites and `lights.rad`, from wherever this PC mounts them (VPKs included);
- the geometry, visibility and lighting steps of the compile plan, with this PC's folders replaced by the worker's.

The worker keeps the files it received in a cache (by content hash), so the next batch only sends what changed. It runs Hammer Pro's own compiler, and nothing else: a job that names another program is refused. The BSP, the leak file and the compile log come back; the map's log on this PC shows the worker's log lines.

Maps that cannot go to a worker compile on this PC, with the reason in their log: another compiler set for the game (Valve's or a custom profile), partial modes (entities only, static props only), `-embed`, or instance files outside the map's folder.

## Other PCs on the network

On each worker PC:

1. Install the same Hammer Pro version.
2. Copy the password file of the main PC (Settings > Compile > Workers shows where it is; it is made the first time) to the worker, or give its path with `--password-file`.
3. Run `hammerpro --worker --lan` (every network interface, answers discovery) or `hammerpro --worker --bind 192.168.1.20` (one address). Without either, the worker listens on 127.0.0.1 only.

Options: `--port N` (default 27960), `--slots N` (maps at once; default: its Parallel jobs setting), `--name NAME`, `--cache DIR`, `--settings FILE`. Stop it with Ctrl+C.

On the main PC, **Settings > Compile > Workers**: turn on **Other PCs on the network**, then **Add** an address (`host` or `host:port`) or **Find on the network** (UDP broadcast on port 27961). **Check** connects to each worker and shows **Ready**, **Busy**, **No answer** or **Refused (password?)**, with its name, cores and slots.

### Security

- The password never crosses the network. Both sides prove they know it (HMAC-SHA-256 over two fresh random values), so a fake worker cannot collect jobs and a stranger cannot send any.
- Every message after that carries a tag under a session key with a sequence number: messages cannot be forged, changed, replayed or reordered. Messages are not encrypted: use workers on a network you trust.
- A worker listens on 127.0.0.1 unless you start it with `--lan` or `--bind`.
- The password needs 12 characters at least; the generated one has 24. Wrong passwords are answered after a pause.
- **Offline only** mode (Settings > Privacy and network) turns workers and discovery off.

## Command line

`hammerpro --batch-compile` uses the workers of Settings > Compile > Workers. Options:

| Option | What it does |
| --- | --- |
| `--local` | This PC only. |
| `--worker ADDR` | Also use this worker (repeat for more). |
| `--password-file F` | The workers' password file. |
| `--no-this-pc` | Only the workers compile (this PC still packs and copies). |

## MCP

`list_workers`, `add_worker`, `remove_worker`, `set_workers`, `discover_workers`, `get_worker_status`, `dispatch_batch`, `get_batch_status` and `cancel_batch`. See [MCP.md](../../MCP.md).

## Tips

- Workers help most with many maps or a few big ones: sending a map and its content takes a few seconds on a network.
- The first batch to a new worker sends every texture the maps use; later batches send only what changed.
- A worker that also has the game installed reads the game's own files for anything not sent.

## Related pages

- [Compile and run window](compile-window.md)
- [Command line](command-line.md)
- [Performance](performance.md)
