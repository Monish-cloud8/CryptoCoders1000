import { useCallback, useEffect, useMemo, useState } from "react";
import {
  columnsForLayout,
  cyclePaneLayout,
  inferLayoutMode,
  paneLayoutLabel,
  readPaneArrangement,
  resolvedPaneColumns,
  writePaneArrangement,
  type PaneArrangement,
  type PaneLayoutMode,
} from "./paneArrangement";

export interface PaneArrangementApi {
  arrangement: PaneArrangement;
  columns: number;
  layoutMode: PaneLayoutMode;
  nextLabel: string;
  visible: boolean;
  cycleLayout: () => void;
  saveArrangement: (next: PaneArrangement) => void;
}

const EMPTY: PaneArrangement = { order: [], columns: null, layoutMode: null };

export function usePaneArrangement(
  workspaceId: string | null,
  terminalIds: string[],
  workspaceColumns: number,
): PaneArrangementApi {
  const signature = terminalIds.join("\u0000");
  const [arrangement, setArrangement] = useState<PaneArrangement>(() =>
    workspaceId === null ? EMPTY : readPaneArrangement(workspaceId, terminalIds),
  );

  useEffect(() => {
    if (workspaceId === null) {
      setArrangement(EMPTY);
      return;
    }
    setArrangement(readPaneArrangement(workspaceId, terminalIds));
  }, [workspaceId, signature]);

  const count = terminalIds.length;
  const layoutMode = arrangement.layoutMode
    ?? inferLayoutMode(arrangement.columns, count, workspaceColumns);
  const columns = resolvedPaneColumns(arrangement, count, workspaceColumns);
  const nextMode = cyclePaneLayout(layoutMode);
  const nextLabel = paneLayoutLabel(nextMode, count);

  const saveArrangement = useCallback(
    (next: PaneArrangement) => {
      setArrangement(next);
      if (workspaceId !== null) writePaneArrangement(workspaceId, next);
    },
    [workspaceId],
  );

  const cycleLayout = useCallback(() => {
    if (workspaceId === null || count < 2) return;
    saveArrangement({
      ...arrangement,
      layoutMode: nextMode,
      columns: columnsForLayout(nextMode, count),
    });
  }, [arrangement, count, nextMode, saveArrangement, workspaceId]);

  return useMemo(
    () => ({
      arrangement,
      columns,
      layoutMode,
      nextLabel,
      visible: workspaceId !== null && count >= 2,
      cycleLayout,
      saveArrangement,
    }),
    [
      arrangement,
      columns,
      count,
      cycleLayout,
      layoutMode,
      nextLabel,
      saveArrangement,
      workspaceId,
    ],
  );
}
