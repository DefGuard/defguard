import type { SVGProps } from 'react';
import { ThemeVariable } from '../../../../defguard-ui/types';

export const TableEmptyIconNoData = (props: SVGProps<SVGSVGElement>) => {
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
      <path
        d="M25.8438 32.7188C30.193 32.7188 33.7188 29.193 33.7188 24.8438C33.7188 20.4945 30.193 16.9688 25.8438 16.9688C21.4945 16.9688 17.9688 20.4945 17.9688 24.8438C17.9688 29.193 21.4945 32.7188 25.8438 32.7188Z"
        fill="#F7F8FA"
        style={{ fill: ThemeVariable.BgMuted }}
      />
      <path
        d="M32.5938 23.7188C32.5938 28.068 29.068 31.5938 24.7188 31.5938C20.3695 31.5938 16.8438 28.068 16.8438 23.7188C16.8438 19.3695 20.3695 15.8438 24.7188 15.8438C29.068 15.8438 32.5938 19.3695 32.5938 23.7188Z"
        stroke="#939CA9"
        strokeLinejoin="round"
        style={{ stroke: ThemeVariable.FgDisabled }}
      />
      <path
        d="M24.7188 19.3425V23.7188L27.3625 26.3625"
        stroke="#939CA9"
        strokeLinejoin="round"
        style={{ stroke: ThemeVariable.FgDisabled }}
      />
    </svg>
  );
};
