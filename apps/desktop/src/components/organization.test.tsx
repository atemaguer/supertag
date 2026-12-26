// @vitest-environment happy-dom

import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import { ActivityFeed, withActivity } from "./organization";

const active = {
  id: "r",
  kind: "Work Session",
  tagId: "core",
  at: 25,
  state: "running",
  detail: "oss",
};
const done = { ...active, id: "d", kind: "Discovery", at: 28, state: "succeeded" };
it("shows active work ahead of newer research without replacing an unread conversation", () => {
  expect(withActivity([done, active], {}).core).toMatchObject({
    preview: "Work Session · running",
    working: true,
  });
  const summaries = { core: { unread: true, preview: "Question" } };
  expect(withActivity([active], summaries)).toEqual(summaries);
  expect(
    withActivity([done], { core: { preview: "Later", lastActivityMs: 30 } }).core?.preview,
  ).toBe("Later");
});
it("keeps assignments and internal activities separate from chat", () => {
  const html = renderToStaticMarkup(
    <ActivityFeed
      tags={[]}
      events={{
        loaded: true,
        rows: [
          active,
          done,
          {
            ...active,
            id: "p",
            kind: "Project",
            state: "ready_for_review",
            detail: "engineering-342",
          },
        ],
      }}
    />,
  );
  for (const part of [
    "Team activity",
    "1 active",
    "Work Session",
    "Discovery",
    "engineering-342",
    "ready for review",
  ])
    expect(html).toContain(part);
});
