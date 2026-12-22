#include <syslog.h>

void warn(unsigned code)
{
  syslog(LOG_WARNING, "code %u", code | 4u);
}
