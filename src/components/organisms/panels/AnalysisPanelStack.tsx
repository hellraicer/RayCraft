import { PluginAnalysisDetailPanel, PluginAnalysisMenuPanel } from '@/components/controls/PluginAnalysisWorkspace';
import { registerPanelStack } from '@/components/layout/FloatingPanelStack';

/**
 * ANALYSIS-mode floating panel group, shown as the "AI Analysis" step: the
 * plugin's menu docks left, the chosen entry's options and result dock right,
 * like Export. The island diagnostics this mode once held are not shown here.
 */
export function AnalysisPanelStack() {
  // Called by FloatingPanelStack while it flattens its children (see registerPanelStack), not rendered as a component. 'use no memo' keeps React Compiler from injecting a useMemoCache hook: the call must stay hook-free.
  'use no memo';
  return (
    <>
      <PluginAnalysisMenuPanel key="analysis-plugin-menu" />
      <PluginAnalysisDetailPanel key="analysis-plugin-detail" />
    </>
  );
}

registerPanelStack(AnalysisPanelStack);
