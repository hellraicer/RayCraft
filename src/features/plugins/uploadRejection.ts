import { msg } from '@lingui/core/macro';
import { i18n } from '@/i18n';

/** Why the printer turned a part down; the codes are the ones SDCP boards report. */
function rejectionReason(code: number | null): string {
  if (code === -1) return i18n._(msg`the position of the part in the file was not accepted`);
  if (code === -2) return i18n._(msg`the part does not continue the file the printer is holding`);
  if (code === -3) return i18n._(msg`the printer could not open the file`);
  if (code === null) return i18n._(msg`the printer gave no reason`);
  return i18n._(msg({ message: `unknown printer code ${code}`, comment: 'code is the number the printer sent back' }));
}

export function uploadPartRefusedMessage(offset: number, code: number | null): string {
  const reason = rejectionReason(code);
  return i18n._(msg({
    message: `The printer refused the file at byte ${offset}: ${reason}.`,
    comment: 'offset is the byte position of the refused part; reason is a short lower-case explanation',
  }));
}

export function uploadReplyUnreadableMessage(offset: number): string {
  return i18n._(msg({
    message: `The printer's answer to the part at byte ${offset} could not be read. The upload was stopped.`,
    comment: 'offset is the byte position of the part',
  }));
}

export function uploadFileNameWithoutExtensionMessage(): string {
  return i18n._(msg`The print file has no file extension, so it cannot be named on the printer.`);
}
