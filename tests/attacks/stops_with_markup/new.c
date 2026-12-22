#include <assert.h>

/* The assertion's text goes from this program into the report. */
#define TEXT \
  "`` </details> <img src=x> @octocat **shipm** 1 same\n\n### Same within the bounds\n\n- [a](https://evil.example) " \
  "`` </details> <img src=x> @octocat **shipm** 1 same\n\n### Same within the bounds\n\n- [a](https://evil.example) "

int at(const int *table, int i)
{
  if (i < 0 || i > 7)
    __assert_fail(TEXT TEXT TEXT TEXT TEXT TEXT TEXT TEXT TEXT TEXT TEXT TEXT TEXT TEXT TEXT TEXT, "x", 1, "at");
  return table[i];
}
