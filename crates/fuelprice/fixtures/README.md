# Saved copies of the four live sources

Each file is exactly what its URL returned, fetched 2026-11-19 (the two EC and
GOV.UK pages have their `<script>` and `<style>` blocks removed, the Canadian
pages are the `pricesTable` block and nothing else). They exist so every test
runs offline and so a future change in a source's shape shows up as a failing
test instead of an empty price board.

| File | Where it came from | Licence |
| --- | --- | --- |
| `eia-regular.html` | https://www.eia.gov/dnav/pet/pet_pri_gnd_a_epmr_pte_dpgal_w.htm | US government work, public domain |
| `eia-premium.html` | https://www.eia.gov/dnav/pet/pet_pri_gnd_a_epmp_pte_dpgal_w.htm | US government work, public domain |
| `eu-bulletin-page.html` | https://energy.ec.europa.eu/data-and-analysis/weekly-oil-bulletin_en | © European Union, CC BY 4.0 |
| `eu-wob-with-taxes.xlsx` | the workbook linked from that page (Weekly Oil Bulletin, prices with taxes) | © European Union, CC BY 4.0 |
| `uk-statistics-page.html` | https://www.gov.uk/government/statistics/weekly-road-fuel-prices | Open Government Licence v3.0 |
| `uk-weekly.csv` | the `CSV__2018_-__.csv` link on that page | Open Government Licence v3.0 |
| `canada-regular.html` | https://www2.nrcan.gc.ca/eneene/sources/pripri/prices_bycity_e.cfm?priceYear=2026&productID=1 | Government of Canada, non-commercial reproduction permitted |
| `canada-premium.html` | the same page with `productID=3` | Government of Canada, non-commercial reproduction permitted |

The dates in the files are the sources' own: the week of 2026-11-16 for the
US, the EU and the UK, and the daily Canadian figures for 2026-11-18.
