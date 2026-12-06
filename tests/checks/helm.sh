#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/../lib.sh"
# check: Helm chart lints and renders valid manifests for each ci/ values file
need helm
need python3
python3 -c 'import yaml' 2>/dev/null || skip "PyYAML is not installed (pip install pyyaml)"
CHART=deploy/helm/hornbill
KUBE_VERSION=1.31.0

step "helm lint (strict)"
for values in "$CHART"/ci/*.yaml; do
  helm lint --strict "$CHART" -f "$values" >/dev/null || fail "helm lint failed for $values"
done

step "required values fail with a clear message"
out="$(helm template t "$CHART" 2>&1 || true)"
echo "$out" | grep -q "publicUrl is required" || fail "missing publicUrl did not fail: $out"
out="$(helm template t "$CHART" --set publicUrl=https://x.example 2>&1 || true)"
echo "$out" | grep -q "postgres.auth.existingSecret" || fail "missing Postgres password did not fail: $out"

rendered="$(mktemp -d)"
trap 'rm -rf "$rendered"' EXIT
for values in "$CHART"/ci/*.yaml; do
  name="$(basename "$values" .yaml)"
  helm template hornbill "$CHART" -f "$values" --kube-version "$KUBE_VERSION" > "$rendered/$name.yaml" \
    || fail "helm template failed for $values"
done

step "rendered output is what each values file asks for"
grep -q 'value: "true"' "$rendered/default-values.yaml" || fail "https publicUrl should make the cookie Secure"
grep -q 'value: "false"' "$rendered/ingress-values.yaml" || fail "http publicUrl should disable the Secure cookie"
grep -q 'podAffinity' "$rendered/default-values.yaml" || fail "RWO library should co-schedule media with the server"
if grep -q 'podAffinity' "$rendered/external-db-values.yaml"; then fail "RWX library should not force co-scheduling"; fi
if grep -q 'kind: StatefulSet' "$rendered/external-db-values.yaml"; then fail "postgres.enabled=false still renders Postgres"; fi
grep -q 'kind: Ingress' "$rendered/ingress-values.yaml" || fail "ingress.enabled did not render an Ingress"
if grep -q 'kind: CronJob' "$rendered/ingress-values.yaml"; then fail "backup.enabled=false still renders the CronJob"; fi
if grep -q 'component: render' "$rendered/default-values.yaml"; then fail "render is off by default"; fi
grep -q 'runtimeClassName: nvidia' "$rendered/render-values.yaml" || fail "render should use the NVIDIA runtime class"
grep -q 'nvidia.com/gpu: 1' "$rendered/render-values.yaml" || fail "render should request one GPU"
grep -q 'compute,utility,video' "$rendered/render-values.yaml" || fail "render needs NVIDIA video capabilities for NVENC"
grep -q 'ghcr.io/awanlabs/hornbill-render:' "$rendered/render-values.yaml" || fail "render should use the hornbill-render image (Chromium)"
grep -q '"http://hornbill-web:3000"' "$rendered/render-values.yaml" || fail "render should reach the web app for the chrome engine"
if grep -q 'component: machine-learning' "$rendered/default-values.yaml"; then fail "machine learning is off by default"; fi
grep -q 'hornbill-machine-learning:.*-cuda' "$rendered/ml-values.yaml" || fail "GPU machine learning should use the -cuda image"
grep -q 'value: ml$' "$rendered/ml-values.yaml" || fail "the ml worker sidecar should run HORNBILL_ROLE=ml"
grep -q 'http://127.0.0.1:3003' "$rendered/ml-values.yaml" || fail "the ml worker should call the service over localhost"
grep -q 'hornbill-ml-cache' "$rendered/ml-values.yaml" || fail "the model cache PVC is missing"

step "no duplicate keys (Kubernetes rejects them; helm doesn't notice)"
python3 - "$rendered"/*.yaml <<'PY' || fail "rendered manifests contain duplicate keys"
import sys
import yaml

class StrictLoader(yaml.SafeLoader):
    pass

def construct_mapping(loader, node, deep=False):
    seen = set()
    for key_node, _ in node.value:
        key = loader.construct_object(key_node, deep=deep)
        if key in seen:
            raise yaml.constructor.ConstructorError(
                None, None, f"duplicate key {key!r}", key_node.start_mark)
        seen.add(key)
    return yaml.SafeLoader.construct_mapping(loader, node, deep)

StrictLoader.add_constructor(
    yaml.resolver.BaseResolver.DEFAULT_MAPPING_TAG, construct_mapping)

failed = False
for path in sys.argv[1:]:
    with open(path) as handle:
        try:
            list(yaml.load_all(handle, Loader=StrictLoader))
        except yaml.YAMLError as error:
            print(f"{path}: {error}")
            failed = True
sys.exit(1 if failed else 0)
PY

if command -v kubeconform >/dev/null 2>&1; then
  step "kubeconform (Kubernetes $KUBE_VERSION schemas)"
  kubeconform -strict -summary -kubernetes-version "$KUBE_VERSION" "$rendered"/*.yaml
else
  echo "kubeconform not installed: skipping schema validation"
fi
