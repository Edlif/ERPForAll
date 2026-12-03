-- SPDX-License-Identifier: MIT OR Apache-2.0
-- The previous timer stored repeating fractions when converting seconds to minutes.
-- Eight fractional places retain the elapsed interval to its original microsecond.
UPDATE mrp_workorder
   SET actual_minutes = round(actual_minutes, 8)
 WHERE actual_minutes <> round(actual_minutes, 8);
