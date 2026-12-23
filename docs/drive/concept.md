# Jalantol · Google Drive uploads

[Open the interactive concept](index.html) · [Desktop preview](desktop.png) · [Mobile preview](mobile.png)

**Proposal for a 20 TB Google account.** Download or open `index.html` locally. The prototype runs offline, with CSS, SVG and JavaScript in one file. Its numbers, devices, transfer rates, verification and schedules are simulated. It requests no credentials, reads no local folders and sends no data. Reload to reset.

![Drive upload queue with three device sources, live speed and budget](desktop.png)

## A typical evening

Choose **New upload → Windows PC → Drone originals** on the Mac. The preview shows 65 GB scanned, 3.2 GB already present and 61.8 GB to upload. Choose a destination and a quiet hour. Close the Mac. In the proposed app, the PC keeps uploading directly to Drive. The next morning, open History to see what was verified, skipped or left for review.

| Source | Suggested folder in My Drive | Example rule |
| --- | --- | --- |
| Windows PC | `Jalantol/Windows PC` | Upload completed footage and project files overnight. Skip caches and partial renders. |
| MacBook Pro | `Jalantol/MacBook Pro` | Upload selected exports while on power. Pause heavy transfers on a metered network. |
| DGX Spark | `Jalantol/DGX Spark` | Upload finished checkpoints and metrics after a run completes. Ignore temporary shards. |

Each machine controls the folders it makes available. Set up a dedicated, upload-only destination by default. Keep local originals, retain previous versions of changed files and never propagate deletions. Do not call an upload a verified backup until its integrity has been checked and a restore has been tested.

## What to ship

### 1. Reliable upload and restore on one machine

- **Connect once.** Use the system browser for OAuth on the host, preferably with the narrow [Drive file scope](https://developers.google.com/workspace/drive/api/guides/api-specific-auth) and an app-created folder. Keep tokens and resumable session URLs out of the dashboard, logs and share directory. Use an OS credential store. Ordinary share keys must never grant control of Drive uploads.
- **Preview first.** Show source, destination, file count, bytes to transfer, skipped files and exclusions. Match by destination ID, relative path, size and content hash. Never skip solely on file name. Preserve intentional copies in other folders.
- **Survive interruption.** Store job state in a local SQLite database outside the shared tree. Begin with two concurrent transfers and 8 MiB chunks. Ask Drive which bytes it accepted after a disconnect. If the session expired, reconcile the destination before restarting the affected file. Restarts should not duplicate completed files. Follow [Google’s resumable upload protocol](https://developers.google.com/workspace/drive/api/guides/manage-uploads).
- **Verify and restore.** Hash bytes during transfer. Recheck the source for changes. Compare size and [Drive’s SHA-256 checksum](https://developers.google.com/workspace/drive/api/reference/rest/v3/files) when available. Without a checksum, label the file “Uploaded · verification pending” and offer a read-back check. A mismatch goes to Review. Restore into a new folder by default.
- **Test before scaling up.** Start with a mixed 10 GB folder. Interrupt the network, restart Jalantol, edit a file mid-upload, rerun the same job, and restore to a clean destination. Confirm the restored hashes, no duplicate completions and no source deletions.

### 2. Control all three sources

Use the Windows PC or the DGX as an always-on coordinator. Each source runs its own Rust worker and uploads directly to Google. Only control messages and job status travel over Tailscale. Closing the browser has no effect. Sleeping source devices show “Waiting for device”. A coordinator cannot upload another machine’s inaccessible files.

- Pair each worker explicitly and allow only host-approved folders. Gate remote controls behind separate owner authorization. Do not expose the upload scheduler to visitors of the file share.
- Use one account budget across workers. Reserve bytes before dispatch, reconcile actual progress and pause new work if the coordinator is unavailable. A bandwidth cap protects video calls. A daily byte budget controls volume. Let users change either independently.
- Schedule by local timezone, show the next run, avoid overlapping scans and offer **Run now**. Serialize jobs targeting the same Drive path. Retry transient rate errors with bounded exponential backoff and jitter. Stop for revoked authorization or insufficient space.

### 3. Make a large archive manageable

Add a searchable restore catalog across all three machines, per-folder retention previews, storage forecasts and a monthly sample restore. Keep deletion and retention changes separate from upload controls. Never auto-delete local data after uploading.

## Plan around the connection

20 TB describes capacity. Use the [Drive storage quota fields](https://developers.google.com/workspace/drive/api/reference/rest/v3/about) to display actual usage, including other Google services where applicable. Identify pooled or unknown limits. Do not assume the whole plan is empty or that a particular amount remains available for upload today.

| Sustained upstream | Approximate time for 1 TB | Approximate time for 20 TB |
| --- | ---: | ---: |
| 50 Mbps | 44 h 27 min | 37 days |
| 100 Mbps | 22 h 13 min | 18.5 days |
| 300 Mbps | 7 h 24 min | 6.2 days |

These are decimal, continuous line-rate estimates before overhead, daily limits, other traffic and retries. At 100 Mbps, theoretical throughput is 12.5 MB/s. For daytime work, try a combined cap of 8 MB/s and adjust after checking call quality.

[Google’s Drive limits](https://developers.google.com/workspace/drive/api/guides/quotas) document 750 GB per user per day for Google Workspace uploads and copies, plus a 5 TB maximum upload file size. Confirm the account type before applying Workspace assumptions to a personal plan. At a voluntary 600 GB/day budget, a full 20 TB would take 34 daily batches. The demo’s budget is a local setting, not a reading from Google.

## Interface and CSS

- **Hierarchy.** Keep one primary action, **New upload**. Put source, destination and transfer plan in one dialog. Keep queued, held and changed files visible. Let people inspect a row without stopping it.
- **States.** Use text such as “Queued”, “File changed” and “On hold” alongside color. Reserve amber for decisions. Show the next step for each issue and preserve progress for unaffected files.
- **Responsive layout.** Use a 1,136 px maximum width with a flexible queue and 322 px sidebar. Below 905 px, stack the metrics after the queue. Below 690 px, give each progress bar a full row. Keep actions reachable by keyboard and respect reduced motion and system dark mode.
- **Visual language.** Use the existing Jalantol road motif, pine green, cream surfaces, a warm yellow capacity bar, tabular numerals and small device icons. See the embedded `<style>` block in [index.html](index.html) for the working CSS.

The prototype demonstrates the queue and controls. The authorization flow, background workers, real schedules, budget coordination, verification and restore remain proposed Rust work.
