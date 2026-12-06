import { Button } from "@/components/ui/button";
import { PanelView } from "@/components/editor/panels/assets/views/base-panel";
import {
	Select,
	SelectContent,
	SelectItem,
	SelectTrigger,
	SelectValue,
} from "@/components/ui/select";
import { useReducer, useRef, useState } from "react";
import { extractTimelineAudio } from "@/media/mediabunny";
import { useEditor } from "@/editor/use-editor";
import { TRANSCRIPTION_DIAGNOSTICS_SCOPE } from "@/transcription/diagnostics";
import { DEFAULT_TRANSCRIPTION_SAMPLE_RATE } from "@/transcription/audio";
import { TRANSCRIPTION_LANGUAGES } from "@/transcription/supported-languages";
import type {
	CaptionChunk,
	TranscriptionLanguage,
	TranscriptionProgress,
} from "@/transcription/types";
import { TRANSCRIPTION_MODELS } from "@/transcription/models";
import {
	TranscriptionJobFailedError,
	chooseTranscriptionTarget,
	serverDeviceLabel,
	transcribeWithFallback,
	type TranscriptionPreference,
	type TranscriptionSettings,
	type TranscriptionTarget,
} from "@/services/transcription/providers";
import { useTranscription } from "@/services/transcription/providers/use-transcription";
import { decodeAudioToFloat32 } from "@/media/audio";
import { buildCaptionChunks } from "@/transcription/caption";
import { insertCaptionChunksAsTextTrack } from "@/subtitles/insert";
import { parseSubtitleFile } from "@/subtitles/parse";
import { Spinner } from "@/components/ui/spinner";
import {
	Section,
	SectionContent,
	SectionField,
	SectionFields,
} from "@/components/section";
import {
	AlertCircleIcon,
	ArrowDownIcon,
	CloudUploadIcon,
} from "@hugeicons/core-free-icons";
import {
	Collapsible,
	CollapsibleContent,
	CollapsibleTrigger,
} from "@/components/ui/collapsible";
import { HugeiconsIcon } from "@hugeicons/react";
import {
	Tooltip,
	TooltipContent,
	TooltipProvider,
	TooltipTrigger,
} from "@/components/ui/tooltip";
import type { DiagnosticSeverity } from "@/diagnostics/types";

const DIAGNOSTIC_BUTTON_VARIANT: Record<
	DiagnosticSeverity,
	"caution" | "destructive-foreground"
> = {
	caution: "caution",
	error: "destructive-foreground",
};

type ProcessingState =
	| { status: "idle"; error: string | null; warnings: string[] }
	| { status: "processing"; step: string };

type ProcessingAction =
	| { type: "start"; step: string }
	| { type: "update_step"; step: string }
	| { type: "succeed"; warnings: string[] }
	| { type: "fail"; error: string };

const PREFERENCE_LABELS: Record<TranscriptionPreference, string> = {
	auto: "Server when available",
	server: "Server",
	browser: "This device",
};

const BACKEND_LABELS: Record<TranscriptionSettings["serverBackend"], string> = {
	default: "Server default",
	"faster-whisper": "faster-whisper",
	onnx: "ONNX (experimental)",
};

function isAbortError(error: unknown): boolean {
	return error instanceof DOMException && error.name === "AbortError";
}

const IDLE_STATE: ProcessingState = {
	status: "idle",
	error: null,
	warnings: [],
};

/* eslint-disable hornbill/prefer-object-params -- React reducers must accept (state, action). */
function processingReducer(
	state: ProcessingState,
	action: ProcessingAction,
): ProcessingState {
	switch (action.type) {
		case "start":
			return { status: "processing", step: action.step };
		case "update_step":
			if (state.status !== "processing") return state;
			return { status: "processing", step: action.step };
		case "succeed":
			return { status: "idle", error: null, warnings: action.warnings };
		case "fail":
			return { status: "idle", error: action.error, warnings: [] };
	}
}
/* eslint-enable hornbill/prefer-object-params */

export function Captions() {
	const [selectedLanguage, setSelectedLanguage] =
		useState<TranscriptionLanguage>("auto");
	const [processing, dispatch] = useReducer(processingReducer, IDLE_STATE);
	const containerRef = useRef<HTMLDivElement>(null);
	const fileInputRef = useRef<HTMLInputElement>(null);
	const abortRef = useRef<AbortController | null>(null);
	const [cancellable, setCancellable] = useState(false);
	const [offerDevice, setOfferDevice] = useState(false);
	const editor = useEditor();
	const { serverMode, settings, updateSettings, health, refreshHealth, providers } =
		useTranscription();
	const serverDevice = serverDeviceLabel({ health });

	const isProcessing = processing.status === "processing";

	const activeDiagnostics = useEditor((e) =>
		e.diagnostics.getActive({ scope: TRANSCRIPTION_DIAGNOSTICS_SCOPE }),
	);

	const handleProgress = (progress: TranscriptionProgress) => {
		if (progress.status === "loading-model") {
			dispatch({
				type: "update_step",
				step: `Loading model ${Math.round(progress.progress)}%`,
			});
		} else if (progress.status === "transcribing") {
			const message = progress.message ?? "Transcribing...";
			const percent = Math.round(progress.progress);
			dispatch({
				type: "update_step",
				step: percent > 0 ? `${message} ${percent}%` : message,
			});
		}
	};

	const insertCaptions = ({
		captions,
	}: {
		captions: CaptionChunk[];
	}): boolean => {
		const trackId = insertCaptionChunksAsTextTrack({ editor, captions });
		return trackId !== null;
	};

	/** `force`: run there and skip the server check (the "on this device" retry). */
	const runTranscription = async ({
		force,
	}: { force?: TranscriptionTarget } = {}) => {
		dispatch({ type: "start", step: "Extracting audio..." });
		setOfferDevice(false);
		const controller = new AbortController();
		abortRef.current = controller;
		try {
			const audioBlob = await extractTimelineAudio({
				tracks: editor.scenes.getActiveScene().tracks,
				mediaAssets: editor.media.getAssets(),
				totalDuration: editor.timeline.getTotalDuration(),
			});

			dispatch({ type: "update_step", step: "Preparing audio..." });
			const { samples } = await decodeAudioToFloat32({
				audioBlob,
				sampleRate: DEFAULT_TRANSCRIPTION_SAMPLE_RATE,
			});

			const choice = force
				? { target: force }
				: chooseTranscriptionTarget({
						preference: settings.preference,
						serverMode,
						health: await refreshHealth(),
					});
			const warnings = choice.notice ? [choice.notice] : [];
			setCancellable(choice.target === "server");

			const { result } = await transcribeWithFallback({
				target: choice.target,
				providers,
				args: {
					audio: samples,
					sampleRate: DEFAULT_TRANSCRIPTION_SAMPLE_RATE,
					language: selectedLanguage,
					modelId: settings.modelId,
					backend:
						settings.serverBackend === "default"
							? undefined
							: settings.serverBackend,
					onProgress: handleProgress,
					signal: controller.signal,
				},
				onFallback: ({ reason }) => {
					setCancellable(false);
					warnings.push(`${reason}, so this ran on your device instead.`);
				},
			});

			dispatch({ type: "update_step", step: "Generating captions..." });
			const captionChunks = buildCaptionChunks({ segments: result.segments });

			if (!insertCaptions({ captions: captionChunks })) {
				dispatch({ type: "fail", error: "No captions were generated" });
				return;
			}

			dispatch({ type: "succeed", warnings });
		} catch (error) {
			if (isAbortError(error)) {
				dispatch({ type: "succeed", warnings: [] });
				return;
			}
			console.error("Transcription failed:", error);
			// The server started but failed: let the user choose to retry locally.
			setOfferDevice(error instanceof TranscriptionJobFailedError);
			dispatch({
				type: "fail",
				error:
					error instanceof Error
						? error.message
						: "An unexpected error occurred",
			});
		} finally {
			abortRef.current = null;
			setCancellable(false);
		}
	};

	const handleGenerateTranscript = () => runTranscription();

	const handleCancel = () => {
		abortRef.current?.abort();
	};

	const handleImportClick = () => {
		fileInputRef.current?.click();
	};

	const handleImportFile = async ({ file }: { file: File }) => {
		dispatch({ type: "start", step: "Reading subtitle file..." });
		try {
			const input = await file.text();
			const result = parseSubtitleFile({
				fileName: file.name,
				input,
			});

			if (result.captions.length === 0) {
				dispatch({
					type: "fail",
					error: "No valid subtitle cues were found in the subtitle file",
				});
				return;
			}

			dispatch({ type: "update_step", step: "Importing subtitles..." });

			if (!insertCaptions({ captions: result.captions })) {
				dispatch({ type: "fail", error: "No captions were generated" });
				return;
			}

			const nextWarnings = [...result.warnings];
			if (result.skippedCueCount > 0) {
				nextWarnings.unshift(
					`Imported ${result.captions.length} subtitle cue(s) and skipped ${result.skippedCueCount} malformed cue(s).`,
				);
			}

			dispatch({ type: "succeed", warnings: nextWarnings });
		} catch (error) {
			console.error("Subtitle import failed:", error);
			dispatch({
				type: "fail",
				error:
					error instanceof Error
						? error.message
						: "An unexpected error occurred",
			});
		}
	};

	const handleFileChange = async ({
		event,
	}: {
		event: React.ChangeEvent<HTMLInputElement>;
	}) => {
		const file = event.target.files?.[0];
		if (event.target) {
			event.target.value = "";
		}
		if (!file) return;

		await handleImportFile({ file });
	};

	const handleLanguageChange = ({ value }: { value: string }) => {
		if (value === "auto") {
			setSelectedLanguage("auto");
			return;
		}

		const matchedLanguage = TRANSCRIPTION_LANGUAGES.find(
			(language) => language.code === value,
		);
		if (!matchedLanguage) return;
		setSelectedLanguage(matchedLanguage.code);
	};

	const error = processing.status === "idle" ? processing.error : null;
	const warnings = processing.status === "idle" ? processing.warnings : [];

	return (
		<PanelView
			title="Captions"
			contentClassName="px-0 flex flex-col h-full"
			actions={
				<TooltipProvider>
					<div className="flex items-center gap-1.5">
						{!isProcessing &&
							activeDiagnostics.map((diagnostic) => (
								<Tooltip key={diagnostic.id}>
									<TooltipTrigger asChild>
										<Button
											variant={DIAGNOSTIC_BUTTON_VARIANT[diagnostic.severity]}
											size="icon"
											aria-label={diagnostic.message}
										>
											<HugeiconsIcon icon={AlertCircleIcon} size={16} />
										</Button>
									</TooltipTrigger>
									<TooltipContent>{diagnostic.message}</TooltipContent>
								</Tooltip>
							))}
						<Button
							type="button"
							variant="outline"
							size="sm"
							onClick={handleImportClick}
							disabled={isProcessing}
							className="items-center justify-center gap-1.5"
						>
							<HugeiconsIcon icon={CloudUploadIcon} />
							Import
						</Button>
					</div>
				</TooltipProvider>
			}
			ref={containerRef}
		>
			<input
				ref={fileInputRef}
				type="file"
				accept=".srt,.ass"
				className="hidden"
				onChange={(event) => void handleFileChange({ event })}
			/>
			<Section
				showTopBorder={false}
				showBottomBorder={false}
				className="flex-1"
			>
				<SectionContent className="flex flex-col gap-4 h-full pt-1">
					<SectionFields>
						<SectionField label="Language">
							<Select
								value={selectedLanguage}
								onValueChange={(value) => handleLanguageChange({ value })}
							>
								<SelectTrigger>
									<SelectValue placeholder="Select a language" />
								</SelectTrigger>
								<SelectContent>
									<SelectItem value="auto">Auto detect</SelectItem>
									{TRANSCRIPTION_LANGUAGES.map((language) => (
										<SelectItem key={language.code} value={language.code}>
											{language.name}
										</SelectItem>
									))}
								</SelectContent>
							</Select>
						</SectionField>
					</SectionFields>

					<Collapsible>
						<CollapsibleTrigger asChild>
							<Button
								type="button"
								variant="ghost"
								size="sm"
								className="group w-full justify-between px-0"
							>
								Advanced
								<HugeiconsIcon
									icon={ArrowDownIcon}
									className="size-4 transition-transform group-data-[state=open]:rotate-180"
								/>
							</Button>
						</CollapsibleTrigger>
						<CollapsibleContent>
							<SectionFields className="pt-2">
								{serverMode && (
									<SectionField label="Transcribe on">
										<Select
											value={settings.preference}
											onValueChange={(value) =>
												updateSettings({ preference: value })
											}
										>
											<SelectTrigger>
												<SelectValue />
											</SelectTrigger>
											<SelectContent>
												{Object.entries(PREFERENCE_LABELS).map(
													([value, label]) => (
														<SelectItem key={value} value={value}>
															{label}
														</SelectItem>
													),
												)}
											</SelectContent>
										</Select>
										<p className="text-muted-foreground text-xs">
											{serverDevice
												? `Server transcription is available (${serverDevice}).`
												: "Server transcription isn't available, so captions are made on this device."}
										</p>
									</SectionField>
								)}
								<SectionField label="Model">
									<Select
										value={settings.modelId}
										onValueChange={(value) =>
											updateSettings({ modelId: value })
										}
									>
										<SelectTrigger>
											<SelectValue />
										</SelectTrigger>
										<SelectContent>
											{TRANSCRIPTION_MODELS.map((model) => (
												<SelectItem key={model.id} value={model.id}>
													{model.name}
												</SelectItem>
											))}
										</SelectContent>
									</Select>
								</SectionField>
								{serverMode && settings.preference !== "browser" && (
									<SectionField label="Server engine">
										<Select
											value={settings.serverBackend}
											onValueChange={(value) =>
												updateSettings({ serverBackend: value })
											}
										>
											<SelectTrigger>
												<SelectValue />
											</SelectTrigger>
											<SelectContent>
												{Object.entries(BACKEND_LABELS).map(
													([value, label]) => (
														<SelectItem
															key={value}
															value={value}
															disabled={
																value !== "default" &&
																health?.transcription?.backends.some(
																	(backend) =>
																		backend.name === value && !backend.available,
																)
															}
														>
															{label}
														</SelectItem>
													),
												)}
											</SelectContent>
										</Select>
									</SectionField>
								)}
							</SectionFields>
						</CollapsibleContent>
					</Collapsible>

					<div className="mt-auto flex gap-2">
						<Button
							type="button"
							className="flex-1"
							onClick={handleGenerateTranscript}
							disabled={isProcessing || activeDiagnostics.length > 0}
						>
							{isProcessing && <Spinner className="mr-1" />}
							{isProcessing ? processing.step : "Generate transcript"}
						</Button>
						{isProcessing && cancellable && (
							<Button type="button" variant="outline" onClick={handleCancel}>
								Cancel
							</Button>
						)}
					</div>
					{error && (
						<div className="bg-destructive/10 border-destructive/20 flex flex-col gap-2 rounded-md border p-3">
							<p className="text-destructive text-sm">{error}</p>
							{offerDevice && (
								<Button
									type="button"
									variant="outline"
									size="sm"
									onClick={() => void runTranscription({ force: "browser" })}
								>
									Transcribe on this device instead
								</Button>
							)}
						</div>
					)}
					{warnings.length > 0 && (
						<div className="rounded-md border border-amber-500/20 bg-amber-500/10 p-3">
							<ul className="space-y-1 text-sm text-amber-700">
								{warnings.map((warning) => (
									<li key={warning}>{warning}</li>
								))}
							</ul>
						</div>
					)}
				</SectionContent>
			</Section>
		</PanelView>
	);
}
