import { m } from '../../paraglide/messages';
import {
  AclProtocolName,
  ConnectionDirection,
  type ConnectionDirectionValue,
  type ConnectionEventFilterOption,
  ConnectionStatus,
  type ConnectionStatusValue,
} from '../../shared/api/types';
import type { SelectionOption } from '../../shared/components/SelectionSection/type';
import { isPresent } from '../../shared/defguard-ui/utils/isPresent';

// Protocols ACL rules can match, plus ICMPv6 which Gateways may report.
export const protocolNames: Record<number, string> = { ...AclProtocolName, 58: 'ICMPv6' };

export const statusLabel = (status: ConnectionStatusValue) =>
  status === ConnectionStatus.Blocked
    ? m.connections_status_blocked()
    : m.connections_status_allowed();

export const directionLabel = (direction: ConnectionDirectionValue) =>
  direction === ConnectionDirection.Inbound
    ? m.connections_direction_inbound()
    : m.connections_direction_outbound();

export const statusFilterOptions: SelectionOption<ConnectionStatusValue>[] =
  Object.values(ConnectionStatus).map((status) => ({
    id: status,
    label: statusLabel(status),
  }));

export const directionFilterOptions: SelectionOption<ConnectionDirectionValue>[] =
  Object.values(ConnectionDirection).map((direction) => ({
    id: direction,
    label: directionLabel(direction),
  }));

export const protocolFilterOptions: SelectionOption<number>[] = Object.entries(
  protocolNames,
).map(([id, label]) => ({ id: Number(id), label }));

export const toSelectionOptions = (
  options: ConnectionEventFilterOption[] | undefined,
): SelectionOption<number>[] =>
  options?.map(({ id, name, context }) => ({
    id,
    label: isPresent(context) ? `${name} (${context})` : name,
    searchFields: isPresent(context) ? [name, context] : [name],
  })) ?? [];
