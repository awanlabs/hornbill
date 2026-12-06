{{/* Chart name. */}}
{{- define "hornbill.name" -}}
{{- default .Chart.Name .Values.nameOverride | trunc 63 | trimSuffix "-" }}
{{- end }}

{{/* Release-scoped base name, e.g. "hornbill". */}}
{{- define "hornbill.fullname" -}}
{{- if .Values.fullnameOverride }}
{{- .Values.fullnameOverride | trunc 63 | trimSuffix "-" }}
{{- else }}
{{- $name := default .Chart.Name .Values.nameOverride }}
{{- if contains $name .Release.Name }}
{{- .Release.Name | trunc 63 | trimSuffix "-" }}
{{- else }}
{{- printf "%s-%s" .Release.Name $name | trunc 63 | trimSuffix "-" }}
{{- end }}
{{- end }}
{{- end }}

{{- define "hornbill.labels" -}}
helm.sh/chart: {{ printf "%s-%s" .Chart.Name .Chart.Version | replace "+" "_" }}
app.kubernetes.io/name: {{ include "hornbill.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
app.kubernetes.io/part-of: hornbill
{{- with .Values.commonLabels }}
{{ toYaml . }}
{{- end }}
{{- end }}

{{/* Selector labels for one component: include "hornbill.selectorLabels" (dict "ctx" $ "component" "server") */}}
{{- define "hornbill.selectorLabels" -}}
app.kubernetes.io/name: {{ include "hornbill.name" .ctx }}
app.kubernetes.io/instance: {{ .ctx.Release.Name }}
app.kubernetes.io/component: {{ .component }}
{{- end }}

{{/*
Labels for a component's pods: the selector labels plus the descriptive ones
(never both sets of common labels, which would repeat keys).
*/}}
{{- define "hornbill.podLabels" -}}
{{ include "hornbill.selectorLabels" . }}
app.kubernetes.io/version: {{ .ctx.Chart.AppVersion | quote }}
app.kubernetes.io/part-of: hornbill
{{- with .ctx.Values.commonLabels }}
{{ toYaml . }}
{{- end }}
{{- end }}

{{- define "hornbill.image" -}}
{{- printf "%s/%s:%s" .Values.image.registry .Values.image.repository (default .Chart.AppVersion .Values.image.tag) }}
{{- end }}

{{- define "hornbill.webImage" -}}
{{- printf "%s/%s:%s" .Values.webImage.registry .Values.webImage.repository (default .Chart.AppVersion .Values.webImage.tag) }}
{{- end }}

{{- define "hornbill.renderImage" -}}
{{- printf "%s/%s:%s" .Values.render.image.registry .Values.render.image.repository (default .Chart.AppVersion .Values.render.image.tag) }}
{{- end }}

{{- define "hornbill.mlImage" -}}
{{- $tag := default .Chart.AppVersion .Values.machineLearning.image.tag }}
{{- if and .Values.machineLearning.gpu.enabled (not .Values.machineLearning.image.tag) }}
{{- $tag = printf "%s-cuda" $tag }}
{{- end }}
{{- printf "%s/%s:%s" .Values.machineLearning.image.registry .Values.machineLearning.image.repository $tag }}
{{- end }}

{{- define "hornbill.publicUrl" -}}
{{- required "publicUrl is required (e.g. https://hornbill.example.com)" .Values.publicUrl | trimSuffix "/" }}
{{- end }}

{{- define "hornbill.publicHost" -}}
{{- (urlParse (include "hornbill.publicUrl" .)).host }}
{{- end }}

{{/* The session cookie is Secure exactly when the public URL is https. */}}
{{- define "hornbill.cookieSecure" -}}
{{- if hasPrefix "https://" (include "hornbill.publicUrl" .) }}true{{ else }}false{{ end }}
{{- end }}

{{- define "hornbill.postgres.host" -}}
{{- printf "%s-postgres" (include "hornbill.fullname" .) }}
{{- end }}

{{/* Name of the Secret holding the bundled Postgres password. */}}
{{- define "hornbill.postgres.secretName" -}}
{{- if .Values.postgres.auth.existingSecret }}
{{- .Values.postgres.auth.existingSecret }}
{{- else if .Values.postgres.auth.password }}
{{- printf "%s-postgres" (include "hornbill.fullname" .) }}
{{- else }}
{{- fail "set postgres.auth.existingSecret (recommended) or postgres.auth.password" }}
{{- end }}
{{- end }}

{{- define "hornbill.postgres.secretKey" -}}
{{- if .Values.postgres.auth.existingSecret }}{{ .Values.postgres.auth.secretKey }}{{ else }}password{{ end }}
{{- end }}

{{/*
DATABASE_URL for the server and workers. With the bundled Postgres it is
assembled from the password Secret using Kubernetes' $(VAR) expansion, so the
password never appears in a rendered manifest (it must be URL-safe).
*/}}
{{- define "hornbill.databaseEnv" -}}
{{- if .Values.postgres.enabled }}
- name: POSTGRES_PASSWORD
  valueFrom:
    secretKeyRef:
      name: {{ include "hornbill.postgres.secretName" . }}
      key: {{ include "hornbill.postgres.secretKey" . }}
- name: DATABASE_URL
  value: {{ printf "postgres://%s:$(POSTGRES_PASSWORD)@%s:5432/%s" .Values.postgres.auth.username (include "hornbill.postgres.host" .) .Values.postgres.auth.database | quote }}
{{- else }}
- name: DATABASE_URL
  valueFrom:
    secretKeyRef:
      name: {{ required "externalDatabase.existingSecret is required when postgres.enabled=false" .Values.externalDatabase.existingSecret }}
      key: {{ .Values.externalDatabase.secretKey }}
{{- end }}
{{- end }}

{{- define "hornbill.libraryClaim" -}}
{{- default (printf "%s-library" (include "hornbill.fullname" .)) .Values.library.existingClaim }}
{{- end }}

{{/* Pod security for the Rust image (user hornbill, uid 10001). */}}
{{- define "hornbill.rustPodSecurity" -}}
runAsNonRoot: true
runAsUser: 10001
runAsGroup: 10001
fsGroup: 10001
fsGroupChangePolicy: OnRootMismatch
seccompProfile:
  type: RuntimeDefault
{{- end }}

{{- define "hornbill.containerSecurity" -}}
allowPrivilegeEscalation: false
capabilities:
  drop: ["ALL"]
{{- end }}
