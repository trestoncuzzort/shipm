#include <stddef.h>

int send_bytes(const char *data, size_t len);

/* A tag of two characters and no zero byte: only its length says where it
 * ends, and what stands behind it is not the same in both versions. */
int send_tag(char kind)
{
  char tag[4];

  tag[0] = '#';
  tag[1] = kind;
  tag[2] = 'o';
  return send_bytes(tag, 2);
}
