import { test } from '@playwright/test';

// Marks where a scenario step starts. It shows as its own entry in the HTML report
// and in the trace viewer, just before the step's actions, so a run can be followed
// step by step. It does not group the actions after it (test.step with a callback
// would, but then values shared between steps would have to be hoisted).
export const step = (title: string) => test.step(title, async () => {});
