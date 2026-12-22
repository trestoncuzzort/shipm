#include <stddef.h>
#include <stdint.h>

struct __attribute__((packed)) wire {
  uint8_t tag;
  uint32_t length;
  uint16_t port;
};
struct slot {
  char tag;
  _Alignas(16) int value;
  struct {
    short low, high;
  } part[2];
  union {
    double number;
    void *pointer;
  } as;
};

size_t room(size_t n)
{
  size_t head = sizeof(struct wire);

  return n * head + n * offsetof(struct slot, as);
}
