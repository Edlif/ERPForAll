/*! SPDX-License-Identifier: MIT OR Apache-2.0 */
// Fixture users work in UTC. A script that opens the web client of a running server imports this file: the browser
// it starts is then in UTC too, and a host in another zone gets no time zone notice over the page.
// A browser that already runs keeps its own zone: override the zone of its page instead.
process.env.TZ = "UTC";
