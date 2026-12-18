import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import { EquipmentDates } from "./EquipmentPage";

const today = "2026-12-17";
const item = { status: "operational" as const, due_on: today, calibration_due_on: today, next_maintenance_on: "2027-01-03" };

it("labels calibration and maintenance independently, including equal dates", () => {
  const html = renderToStaticMarkup(<EquipmentDates item={item} today={today} />);
  expect(html).toContain("Calibration due ");
  expect(html).toContain("Maintenance due ");
  expect(html).toContain(today + "</time> · Today");
  expect(html).toContain(item.next_maintenance_on);
  expect(html).not.toContain("Next action");
  const tied = renderToStaticMarkup(<EquipmentDates item={{...item, next_maintenance_on:today}} today={today} />);
  expect(tied.match(/ · Today/g)).toHaveLength(2);
});

it("retains earlier work and suppresses reminders for retired equipment", () => {
  const earlier = {...item, due_on:"2026-12-10"};
  const html = renderToStaticMarkup(<EquipmentDates item={earlier} today={today} />);
  expect(html).toContain("Next action");
  expect(html.match(/ · Overdue/g)).toHaveLength(1);
  expect(renderToStaticMarkup(<EquipmentDates item={{...earlier, status:"retired"}} today={today} />)).toBe("");
});
