# Hornbill Helm chart

Deploys the Hornbill API server, media worker, web editor and (optionally) a
bundled Postgres with nightly backups.

```bash
kubectl create namespace hornbill
kubectl -n hornbill create secret generic hornbill-postgres \
  --from-literal=password="$(openssl rand -hex 24)"

helm upgrade --install hornbill deploy/helm/hornbill -n hornbill \
  --set publicUrl=https://hornbill.example.com \
  --set postgres.auth.existingSecret=hornbill-postgres
```

Then point your Cloudflare Tunnel or Ingress at the `hornbill-web` Service and
open `publicUrl` to create the admin account.

- Full guide (ArgoCD, exposure, updates, backups): [docs/deployment/kubernetes.md](../../../docs/deployment/kubernetes.md)
- All options: [values.yaml](values.yaml)
- Example ArgoCD Application: [deploy/argocd/hornbill-application.yaml](../../argocd/hornbill-application.yaml)

Development: `tests/run.sh helm` lints the chart and renders every
`ci/*.yaml` values file. Bump `version` in `Chart.yaml` with every change.
