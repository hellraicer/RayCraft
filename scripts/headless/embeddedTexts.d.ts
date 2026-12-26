/** Virtual module of the installed bundle (build-headless-bundle.mjs): texts read at build time. */
declare module 'raycraft-embedded:texts' {
  /** `src/locales/de.po`. */
  export const po: string;
  /** `src/features/slicing/sliceFailure.ts` (only its foot calibration messages are used). */
  export const failure: string;
}
