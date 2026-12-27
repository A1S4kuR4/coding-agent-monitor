import { invoke } from "@tauri-apps/api/core";
import type {
  RefreshTrigger,
  UsageCollectionState,
} from "../types/usage";

export function fetchUsageState(): Promise<UsageCollectionState> {
  return invoke<UsageCollectionState>("get_usage_state");
}

export function refreshUsageState(
  trigger: RefreshTrigger, traceId?: number,
): Promise<UsageCollectionState> {
  return invoke<UsageCollectionState>("refresh_usage_state", traceId === undefined ? { trigger } : { trigger, traceId });
}

export function fetchUsageHistory(days: 7 | 30, traceId?: number): Promise<import("../types/usage").HistoryUsage> {
  return invoke("get_usage_history", traceId === undefined ? { days } : { days, traceId });
}
