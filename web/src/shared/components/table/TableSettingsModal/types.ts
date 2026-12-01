export type TableSettingsColumn = {
  id: string;
  label: string;
  visible: boolean;
  canHide: boolean;
};

export const TableSettingsColumnLock = {
  LastVisible: 'last-visible',
  NotHideable: 'not-hideable',
} as const;

export type TableSettingsColumnLockValue =
  (typeof TableSettingsColumnLock)[keyof typeof TableSettingsColumnLock];
