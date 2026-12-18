<?php

namespace App\Controller;

use Symfony\Component\HttpFoundation\Response;
use Symfony\Component\Routing\Attribute\Route;

/** The first page. Replace it with your own. */
class HomeController
{
    #[Route('/', name: 'home')]
    public function index(): Response
    {
        return new Response('<!doctype html><title>Symfony</title><h1>Symfony is ready.</h1>');
    }
}
