# Deploying on Kubernetes

Hornbill ships a Helm chart (`deploy/helm/hornbill`) and two images on GitHub
Container Registry, built by `.github/workflows/release.yml`:

| Image | Contents |
|---|---|
| `ghcr.io/awanlabs/hornbill-server` | API server and workers (`HORNBILL_ROLE=server\|media\|render`), with ffmpeg |
| `ghcr.io/awanlabs/hornbill-web` | Web editor (Next.js), proxies `/hornbill-api` to the server |

Tags (amd64 only for now; details in [releasing](../releasing.md)):

| Tag | Moves? | Meaning |
|---|---|---|
| `0.1.0-alpha.1` | no | One exact release. Pin this. |
| `alpha`, `beta`, `rc` | yes | Newest release on that channel |
| `latest`, `0.1` | yes | Newest stable release (none yet: Hornbill is pre-alpha) |
| `main` | yes | Every merge to main (development) |
| `sha-<short>` | no | One commit |

Images are pushed by the workflow in `awanlabs/hornbill` with its own
`GITHUB_TOKEN` (the workflow requests `packages: write`). Forks skip the
release job.

## What gets deployed

```mermaid
flowchart LR
    user["Browser"] --> edge["Cloudflare Tunnel / Ingress"]
    edge --> web["web (Next.js)"]
    web -->|"/hornbill-api → HORNBILL_API_URL"| server["server"]
    server --> pg[("postgres StatefulSet")]
    media["media worker"] --> pg
    server --> lib[("library PVC /data")]
    media --> lib
    backup["pg_dump CronJob"] --> pg
```

- Only the web Service needs to be reachable from outside. The browser talks to
  the API through `/hornbill-api` on the same origin, so there's no CORS and
  the session cookie just works.
- The server runs as a single replica (rate limiting and in-progress uploads
  are in memory) and runs migrations on startup.
- `library` holds originals and proxies. On a ReadWriteOnce volume (k3s
  local-path), media is scheduled on the server's node automatically. On
  ReadWriteMany storage they can run anywhere.
- PVCs survive `helm uninstall` / deleting the ArgoCD app.

## First install (ArgoCD)

1. **Make the images pullable.** After the first release run, open the two
   packages on GitHub (the org's Packages tab → `hornbill`, `hornbill-web` →
   Package settings) and set the visibility to **Public**. Otherwise add an
   `imagePullSecrets` entry with a GHCR token.
2. **Create the namespace and Postgres password** (hex, so it is URL-safe):
   ```bash
   kubectl create namespace hornbill
   kubectl -n hornbill create secret generic hornbill-postgres \
     --from-literal=password="$(openssl rand -hex 24)"
   ```
3. **Create the Application** from `deploy/argocd/hornbill-application.yaml`
   with your `publicUrl`, then **Sync** in ArgoCD.
4. **Expose the web Service.** With Cloudflare Tunnel, add a public hostname
   pointing at `http://hornbill-web.hornbill.svc.cluster.local:3000`. Or set
   `ingress.enabled=true` (Traefik on k3s needs no extra annotations; with
   ingress-nginx add `nginx.ingress.kubernetes.io/proxy-body-size: "0"` for
   upload chunks).
5. Open `publicUrl` and create the admin account.

Without ArgoCD:

```bash
helm upgrade --install hornbill deploy/helm/hornbill -n hornbill \
  --set publicUrl=https://hornbill.example.com \
  --set postgres.auth.existingSecret=hornbill-postgres
```

## Updating

Point `targetRevision` at the new release tag (the chart's `appVersion`
follows it), or set `image.tag` / `webImage.tag` to the new version, then
sync. Following a moving tag (`alpha`, `main`) needs `pullPolicy: Always`
and a rollout restart. Read the release notes first: before 1.0, any minor
or pre-release can include breaking changes.
Migrations run when the new server starts.

## Server export (render worker)

Off by default (`render.enabled`). The render worker runs on the GPU node,
requests one GPU (a time-slicing replica is enough) and uses the NVIDIA
runtime class:

```yaml
render:
  enabled: true
  engine: chrome      # default engine: chrome | native (experimental) | auto
  encoder: auto       # auto (NVENC if it works) | nvenc | cpu
  nodeSelector:
    kubernetes.io/hostname: haziq-homelab
```

Check NVENC inside the pod:

```bash
kubectl -n hornbill exec deploy/hornbill-render -- hornbill-render selftest
curl -s https://<host>/hornbill-api/api/health   # "gpu": "available", render.gpus[...]
```

GPU jobs run one at a time per node (queue concurrency slot `gpu:<node>`,
shared with the future ML worker).

The render worker uses the `hornbill-render` image (Rust + ffmpeg +
Chromium). The chrome engine opens the web app at
`http://hornbill-web:3000/render/…` inside the cluster. WebGL runs on the CPU
by default; try `render.chrome.gl: gpu` on the NVIDIA node for speed. To see
the render page's console, set `render.chrome.extraFlags: --log-level=0` and
`render.logLevel: info,hornbill_render::chromium=debug`.

## Server transcription (machine learning)

Off by default (`machineLearning.enabled`). One pod runs the Python
machine-learning service (`hornbill-machine-learning`, the `-cuda` tag when
`machineLearning.gpu.enabled`) and the Rust ml worker as a sidecar. The
worker claims transcription jobs in the same GPU slot as the render worker,
so they never use the GPU at the same time.

```yaml
machineLearning:
  enabled: true
  backend: faster-whisper      # or onnx (experimental, the browser's models)
  preload: ""                  # e.g. faster-whisper:whisper-small
  nodeSelector:
    kubernetes.io/hostname: haziq-homelab
```

Models download on first use into the `hornbill-ml-cache` PVC (20 Gi). On a
GPU each model unloads right after its job (`modelTtl` empty), giving the 3 GB
back to the render worker. Check it with
`curl -s https://<host>/hornbill-api/api/health`: `transcription.available`
should be true and the backends should show `device: cuda`.

## Values you'll likely touch

| Value | Default | Notes |
|---|---|---|
| `publicUrl` | required | Exact browser origin. Sets the CSRF origin check and the Secure cookie (https). |
| `image.tag`, `webImage.tag` | chart appVersion | Pin versions in production. |
| `library.size` / `storageClass` / `accessMode` | 200Gi / default / RWO | Your media lives here. |
| `postgres.enabled` | true | false + `externalDatabase.existingSecret` (key `DATABASE_URL`) for your own Postgres. |
| `postgres.backup.*` | nightly, 14 days | Dumps go to the `hornbill-backups` PVC. |
| `server.maxUploadBytes` | 20 GiB | Largest single upload. |
| `web.soundSearchSecret` | unset | Secret with `FREESOUND_*` / `UPSTASH_*` to enable sound search. |
| `render.enabled`, `render.engine`, `render.encoder` | off, chrome, auto | Server export worker and its defaults. |
| `*.nodeSelector`, `*.tolerations`, `*.affinity`, `*.resources` | | Per component; GPU workers will be pinned this way. |

See `deploy/helm/hornbill/values.yaml` for everything.

## Backups

- **Database:** the CronJob writes `pg_dump --format=custom` files to the
  backups PVC. Restore with `pg_restore --clean --dbname=...`.
- **Media:** back up the library PVC with your usual tool (Velero, restic,
  snapshotting the local-path directory). The database only stores paths.
