import { useQuery } from '@tanstack/react-query';
import { Link } from '@tanstack/react-router';
import { m } from '../../../../paraglide/messages';
import { DescriptionBlock } from '../../../../shared/components/DescriptionBlock/DescriptionBlock';
import { isPresent } from '../../../../shared/defguard-ui/utils/isPresent';
import { getSettingsQueryOptions } from '../../../../shared/query';

const formatDays = (days: number) =>
  days === 1 ? m.settings_duration_one_day() : m.settings_duration_days({ days });

// With the purge disabled nothing is deleted, and the retention sentence would be false.
export const ConnectionLogDescription = () => {
  const { data: settings } = useQuery(getSettingsQueryOptions);
  const retentionDays = settings?.enable_connection_event_purge
    ? settings.connection_event_purge_threshold_days
    : undefined;

  return (
    <DescriptionBlock title={m.location_connection_log_title()}>
      <p>
        {m.location_connection_log_description()}
        {isPresent(retentionDays) && (
          <>
            {' '}
            {m.location_connection_log_retention_before_link({
              duration: formatDays(retentionDays),
            })}{' '}
            <Link to="/settings/instance" target="_blank" rel="noreferrer">
              {m.location_connection_log_retention_link()}
            </Link>
            {m.location_connection_log_retention_after_link()}
          </>
        )}
      </p>
    </DescriptionBlock>
  );
};
