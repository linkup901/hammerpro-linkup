[Documentation](../README.md) > Compiler > Compile workers

# Compile workers

A [batch compile](compile-window.md#batch-compile) can use more machines than this PC:

- **This PC**, with its **Parallel jobs**.
- **Other PCs on the network** that run `hammerpro --worker`.
- **Cloud machines** rented on Vast.ai for the length of one map each.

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
- Every message after that carries a tag under a session key with a sequence number: messages cannot be forged, changed, replayed or reordered. Messages are not encrypted: use workers on a network you trust, or through a tunnel (the cloud machines are always reached through SSH).
- A worker listens on 127.0.0.1 unless you start it with `--lan` or `--bind`.
- The password needs 12 characters at least; the generated one has 24. Wrong passwords are answered after a pause.
- **Offline only** mode turns workers, discovery and the cloud off.

## Cloud machines (Vast.ai)

Turn on **Cloud (Vast.ai)** and set:

- **API key file**: a file that holds your Vast API key. Hammer Pro stores only the path. The key is read into memory when needed, is given to `curl` on its standard input (never on a command line), and never appears in a log or an error.
- **SSH key**: a private key; the `.pub` file beside it is added to each machine. Hammer Pro uses the system's `ssh` and `scp`.
- **Spending cap per batch** (default $3), **Machines at most** (default 4), **Price limit per hour** (default $0.60).

When a batch starts with the cloud on, Hammer Pro asks Vast for offers (verified, reliability 0.98 or better, at least 8 CPU cores, cheapest per core first) and shows an estimate: one machine per map, the biggest maps first, setup time included. Maps that would pass the cap stay on this PC. **Nothing is rented until you confirm** (**Rent and compile**; **Compile without the cloud** skips it).

For each machine Hammer Pro then rents the offer, waits for SSH, installs Wine, uploads `hammerpro.exe`, starts `hammerpro --worker` bound to the machine's loopback and reaches it through an SSH tunnel. Each machine gets its own random password. The compiler is a Windows program; the machines run a stock Ubuntu image (`vastai/base-image:stock-ubuntu24.04`, Wine 9).

The money rules are enforced in the program, not only in the window:

- No machine is rented if the projected spend of the batch would pass the cap, or past the machine limit (a re-rent counts).
- A watchdog destroys every machine of the batch when the spend (price per hour times the time each machine existed) reaches the cap.
- Each machine is destroyed as soon as its map is done, and on any error, timeout or cancel; when the batch ends Hammer Pro lists the account and destroys anything of the batch still there; closing Hammer Pro destroys what is left; and the next session first destroys any instance labelled `hammerpro-worker-` that a crash left behind.

The batch summary ends with the instance ids, how long each existed, the estimated spend, the spend Vast billed (credit before and after) and any instance still listed.

## Command line

`hammerpro --batch-compile` uses the workers of Settings > Compile > Workers. Options:

| Option | What it does |
| --- | --- |
| `--local` | This PC only. |
| `--worker ADDR` | Also use this worker (repeat for more). |
| `--password-file F` | The workers' password file. |
| `--no-this-pc` | Only the workers compile (this PC still packs and copies). |
| `--cloud` | Rent cloud machines (with the settings' files, or `--cloud-key-file F` and `--ssh-key-file F`). |
| `--cloud-cap USD`, `--cloud-machines N`, `--cloud-max-dph USD` | The limits of this batch. |
| `--estimate-only` | Print the estimate as JSON and stop. |
| `--yes` | Accept the estimate without asking (otherwise it asks on the console). |
| `--cloud-report F` | Write the cloud report (instances, seconds, spend) as JSON. |

The exit code is 3 when a cloud instance is still listed after the batch.

## MCP

`list_workers`, `add_worker`, `remove_worker`, `set_workers`, `discover_workers`, `get_worker_status`, `estimate_cloud_batch` (gives a `confirm_token`, valid 15 minutes), `dispatch_batch` (rents only with that token), `get_batch_status` and `cancel_batch`. See [MCP.md](../../MCP.md).

## Tips

- Workers help most with many maps or a few big ones: sending a map and its content takes a few seconds on a network, and a cloud machine needs about 5 to 10 minutes to start.
- The first batch to a new worker sends every texture the maps use; later batches send only what changed.
- A worker that also has the game installed reads the game's own files for anything not sent.

## Related pages

- [Compile and run window](compile-window.md)
- [Command line](command-line.md)
- [Performance](performance.md)
