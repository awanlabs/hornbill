/** The parts of an AudioBuffer the encoder needs (testable without Web Audio). */
export interface PcmSource {
	numberOfChannels: number;
	sampleRate: number;
	length: number;
	getChannelData(channel: number): Float32Array;
}

/** 16-bit PCM WAV, channels interleaved. */
export function encodeWav({ audio }: { audio: PcmSource }): ArrayBuffer {
	const channels = audio.numberOfChannels;
	const bytesPerSample = 2;
	const dataBytes = audio.length * channels * bytesPerSample;
	const buffer = new ArrayBuffer(44 + dataBytes);
	const view = new DataView(buffer);
	const ascii = ({ offset, text }: { offset: number; text: string }) => {
		for (let i = 0; i < text.length; i++) view.setUint8(offset + i, text.charCodeAt(i));
	};

	ascii({ offset: 0, text: "RIFF" });
	view.setUint32(4, 36 + dataBytes, true);
	ascii({ offset: 8, text: "WAVE" });
	ascii({ offset: 12, text: "fmt " });
	view.setUint32(16, 16, true); // fmt chunk size
	view.setUint16(20, 1, true); // PCM
	view.setUint16(22, channels, true);
	view.setUint32(24, audio.sampleRate, true);
	view.setUint32(28, audio.sampleRate * channels * bytesPerSample, true);
	view.setUint16(32, channels * bytesPerSample, true);
	view.setUint16(34, 16, true);
	ascii({ offset: 36, text: "data" });
	view.setUint32(40, dataBytes, true);

	const data = Array.from({ length: channels }, (_, channel) => audio.getChannelData(channel));
	let offset = 44;
	for (let i = 0; i < audio.length; i++) {
		for (let channel = 0; channel < channels; channel++) {
			const sample = Math.max(-1, Math.min(1, data[channel][i] ?? 0));
			view.setInt16(offset, sample < 0 ? sample * 0x8000 : sample * 0x7fff, true);
			offset += bytesPerSample;
		}
	}
	return buffer;
}
