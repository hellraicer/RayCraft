export interface VerticalMenuPlacementInput {
  triggerTop: number;
  triggerBottom: number;
  menuHeight: number;
  viewportHeight: number;
  gap?: number;
  margin?: number;
}

export interface VerticalMenuPlacement {
  placement: 'below' | 'above';
  top: number;
  /** Set only when the menu fits on neither side and must scroll. */
  maxHeight?: number;
}

/** Opens below the trigger when it fits, else above, else on the larger side with a height cap. */
export function placeMenuVertically({
  triggerTop,
  triggerBottom,
  menuHeight,
  viewportHeight,
  gap = 6,
  margin = 8,
}: VerticalMenuPlacementInput): VerticalMenuPlacement {
  const belowSpace = viewportHeight - (triggerBottom + gap) - margin;
  const aboveSpace = triggerTop - gap - margin;

  if (menuHeight <= belowSpace) return { placement: 'below', top: triggerBottom + gap };
  if (menuHeight <= aboveSpace) return { placement: 'above', top: triggerTop - gap - menuHeight };

  if (aboveSpace > belowSpace) {
    const maxHeight = Math.max(0, aboveSpace);
    return { placement: 'above', top: triggerTop - gap - maxHeight, maxHeight };
  }
  return { placement: 'below', top: triggerBottom + gap, maxHeight: Math.max(0, belowSpace) };
}
