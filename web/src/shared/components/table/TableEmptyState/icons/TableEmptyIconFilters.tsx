import { type SVGProps, useId } from 'react';
import { ThemeVariable } from '../../../../defguard-ui/types';

export const TableEmptyIconFilters = (props: SVGProps<SVGSVGElement>) => {
  const id = useId();
  return (
    <svg
      width="48"
      height="48"
      viewBox="0 0 48 48"
      fill="none"
      xmlns="http://www.w3.org/2000/svg"
      {...props}
    >
      <rect
        x="0.5"
        y="0.5"
        width="47"
        height="47"
        rx="23.5"
        stroke="#A2ACBA"
        strokeDasharray="2 2"
        style={{ stroke: ThemeVariable.BorderFaded }}
      />
      <g clipPath={`url(#${id})`}>
        <path
          d="M15 18.9375H33"
          stroke="#939CA9"
          strokeLinejoin="round"
          style={{ stroke: ThemeVariable.FgDisabled }}
        />
        <path
          d="M17.7643 24H30.2357"
          stroke="#939CA9"
          strokeLinejoin="round"
          style={{ stroke: ThemeVariable.FgDisabled }}
        />
        <path
          d="M21.9686 29.0625H26.0314"
          stroke="#939CA9"
          strokeLinejoin="round"
          style={{ stroke: ThemeVariable.FgDisabled }}
        />
      </g>
      <defs>
        <clipPath id={id}>
          <rect width="18" height="12" fill="white" transform="translate(15 18)" />
        </clipPath>
      </defs>
    </svg>
  );
};
